//! The live channel: one WebSocket per browser tab, from FinStats to its own pages, carrying what changes on its own
//! (who is playing, what is downloading, the status bar's numbers). Page loads stay on HTTP; this only tells a page that
//! something it already shows has changed.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::auth::{AuthUser, Presented};
use crate::grants::{Group, Level};
use crate::state::{ApiError, App};

/// What a client may subscribe to. More (jobs, tasks, notifications) fit the same frame.
pub const TOPICS: [&str; 3] = ["now_playing", "downloads", "summary"];

/// The version every frame carries, per topic. A frame's `data` is exactly what the topic's GET answers.
pub const FRAME_V: u32 = 1;

/// How far ahead of the clock a page shows the server may be before a push corrects it (`AHEAD_OK_S` in `play-clock.ts`).
const AHEAD_OK_S: i64 = 3;
/// And how far behind: clients report to Jellyfin about every 10 s, so a position trails by that much (`BEHIND_OK_S`).
const BEHIND_OK_S: i64 = 15;

/// A message from the page.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    Subscribe { topics: Vec<String> },
    Unsubscribe { topics: Vec<String> },
    /// Whether the tab is on screen. A hidden tab keeps its subscriptions but stops vouching for anybody looking.
    Visible { visible: bool },
    /// Does this connection still carry? Answered `{"type": "pong"}` at once. A path that died silently closes nothing
    /// on the page's side, and on a quiet evening nothing is pushed: only an answer it asked for tells the two apart.
    Ping,
}

/// One frame of a topic: `{"type": topic, "v": 1, "data": …}`.
pub fn frame(topic: &str, data: &Value) -> String {
    json!({ "type": topic, "v": FRAME_V, "data": data }).to_string()
}

/// Everything a now-playing card draws, minus the numbers that move every second (`<NowPlayingCard>` in `now-playing.tsx`): the
/// position, the time watched and how far a transcode has got. Two readings of the same shape need no push.
pub fn shape(sessions: &[Value]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for s in sessions {
        let mut s = s.clone();
        s["position_s"] = json!(0);
        s["watched_s"] = json!(0);
        if s["transcode"].is_object() {
            s["transcode"]["progress"] = json!(0);
        }
        s.to_string().hash(&mut h);
    }
    h.finish()
}

/// Where a page last drew a stream's clock: a position, when, and whether it was counting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown {
    pub pos: i64,
    pub at: i64,
    pub paused: bool,
}

/// Whether a stream's position has left the course its clock is on: a seek, or drift the page would correct. A page's
/// clock runs on from the last position it was given, one second per second while playing; a reading within the
/// page's own tolerance of that is not news.
pub fn off_course(shown: &Shown, pos: i64, now: i64) -> bool {
    let expected = if shown.paused { shown.pos } else { shown.pos + (now - shown.at) };
    let drift = pos - expected;
    drift > AHEAD_OK_S || -drift > BEHIND_OK_S
}

/// The clocks pages were last given, by stream key.
#[derive(Debug, Default)]
pub struct Course(HashMap<String, Shown>);

impl Course {
    /// Remember what was just pushed. A stream still on its course keeps the clock it had, as the page does
    /// (`play-clock.ts`): begun again at every push, another stream's pauses hid how far this one had drifted.
    pub fn set(&mut self, sessions: &[Value], now: i64) {
        let old = std::mem::take(&mut self.0);
        self.0 = sessions
            .iter()
            .filter_map(|s| {
                let key = s["key"].as_str()?.to_string();
                let new = Shown { pos: s["position_s"].as_i64().unwrap_or(0), at: now, paused: s["is_paused"].as_bool().unwrap_or(false) };
                let kept = old.get(&key).filter(|o| o.paused == new.paused && !off_course(o, new.pos, now)).copied();
                Some((key, kept.unwrap_or(new)))
            })
            .collect();
    }

    /// Whether any stream in this reading has left its course.
    pub fn moved(&self, sessions: &[Value], now: i64) -> bool {
        sessions.iter().any(|s| {
            let (Some(key), Some(pos)) = (s["key"].as_str(), s["position_s"].as_i64()) else { return false };
            self.0.get(key).is_some_and(|shown| off_course(shown, pos, now))
        })
    }
}

/// What one page was last sent of now playing: the shape of its cards and where their clocks were set. A page is sent
/// now playing again only when its own answer is news by these, never because the server's picture moved: somebody
/// else's pause is not news to a person who sees only their own streams, and a frame sent just then would say when it
/// happened.
#[derive(Debug, Default)]
pub struct Drawn {
    shape: Option<u64>,
    course: Course,
}

impl Drawn {
    pub fn news(&self, own: &[Value], now: i64) -> bool {
        self.shape != Some(shape(own)) || self.course.moved(own, now)
    }

    pub fn set(&mut self, own: &[Value], now: i64) {
        self.shape = Some(shape(own));
        self.course.set(own, now);
    }
}

/// Whether a connection vouches for somebody looking at the queue: only a visible tab subscribed to it, the rule
/// `visibleOnly` held for the poll it replaces. A forgotten background tab must not keep Sonarr and Radarr on 5 s.
pub fn stamps(subscribed: bool, visible: bool) -> bool {
    subscribed && visible
}

/// How many live connections one person may hold at once: a tab each, and a person rarely has more than a few. Beyond it
/// the oldest gives way, as the oldest session does: a page frozen in a browser's back/forward cache, or a connection
/// that died somewhere on the way without a word, would otherwise hold a seat that nobody is using.
pub const PER_PERSON: usize = 20;

/// One connection's seat: its number, how it is told that a newer connection of the same person took its place, and
/// how it is told that its own access may have changed.
pub struct Ticket {
    pub id: u64,
    pub gone: Arc<tokio::sync::Notify>,
    pub recheck: Arc<tokio::sync::Notify>,
}

/// One connection as its seat keeps it: the key it came with, if it came with one.
struct Occupant {
    id: u64,
    gone: Arc<tokio::sync::Notify>,
    recheck: Arc<tokio::sync::Notify>,
    key: Option<i64>,
}

/// One person's connections, oldest first.
type Held = std::collections::VecDeque<Occupant>;

/// Who holds which connections.
#[derive(Default)]
pub struct Seats {
    held: Mutex<HashMap<String, Held>>,
    next: std::sync::atomic::AtomicU64,
}

impl Seats {
    /// A seat for this person, on a connection that came with this key (or a session). One who already holds
    /// [`PER_PERSON`] has their oldest told to go.
    pub fn take(&self, user_id: &str, key: Option<i64>) -> Ticket {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (gone, recheck) = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()));
        let mut held = self.held.lock().unwrap();
        let mine = held.entry(user_id.to_string()).or_default();
        if mine.len() >= PER_PERSON
            && let Some(oldest) = mine.pop_front()
        {
            oldest.gone.notify_one(); // kept as a permit if that connection is not listening at this instant
        }
        mine.push_back(Occupant { id, gone: gone.clone(), recheck: recheck.clone(), key });
        Ticket { id, gone, recheck }
    }

    /// Ask every connection `which` picks to read its access again (a permit each, kept until it listens).
    fn ask(&self, which: impl Fn(&str, &Occupant) -> bool) {
        for (user_id, mine) in self.held.lock().unwrap().iter() {
            mine.iter().filter(|o| which(user_id, o)).for_each(|o| o.recheck.notify_one());
        }
    }

    /// The connection has ended. A seat already given up to a newer one changes nothing.
    pub fn leave(&self, user_id: &str, id: u64) {
        let mut held = self.held.lock().unwrap();
        if let Some(mine) = held.get_mut(user_id) {
            mine.retain(|o| o.id != id);
            if mine.is_empty() {
                held.remove(user_id);
            }
        }
    }

    /// Connections open now.
    pub fn open(&self) -> usize {
        self.held.lock().unwrap().values().map(|m| m.len()).sum()
    }
}

// ---------------------------------------------------------------- the feed: one latest value per topic

/// Ping a quiet connection this often: on an evening nobody watches nothing is pushed, and a proxy closes a socket that
/// says nothing (nginx after 60 s by default).
const PING_EVERY: Duration = Duration::from_secs(25);
/// A connection that has answered nothing, not even a ping, for this long is gone, and its task ends.
const SILENT_FOR: Duration = Duration::from_secs(80);
/// Re-read who a connection speaks for at least this often, whatever else happens: a socket lives for hours, and a
/// session signed out, a key revoked or a demotion read from Jellyfin must reach it as it reaches a request.
const RESOLVE_EVERY: Duration = Duration::from_secs(30);
/// The status bar's numbers also come from the database (plays, the last library read), which nothing in memory
/// announces: they are asked again this often while somebody shows them, and sent only when they differ.
const SUMMARY_EVERY: Duration = Duration::from_secs(30);
/// How often a visible tab on the queue stamps it as watched: inside the queue's own `WATCHING_FOR_S` (20 s).
const STAMP_EVERY: Duration = Duration::from_secs(10);
/// How often the watcher looks at what the collector and the queue last wrote.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// What a page may send: four kinds of short message.
const MESSAGE_MAX: usize = 4096;
/// A page that stops reading must not hold its connection's task: a send that cannot be written within this long ends
/// the connection. Without it a reader who never read pinned the task, its socket and its buffers for good, a seat given
/// way included (the task that would have closed it was the one waiting).
const SEND_WITHIN: Duration = Duration::from_secs(10);
/// Close codes: the credential no longer opens FinStats.
const CLOSE_SIGNED_OUT: u16 = 4401;
/// …and: this person opened more than [`PER_PERSON`], and this was the oldest. The page polls rather than coming back.
const CLOSE_REPLACED: u16 = 4429;
/// …and: the page sent more than [`MESSAGES_PER_S`] allows (a policy violation).
const CLOSE_TOO_FAST: u16 = 1008;
/// What a page may send, on average and at once. `live.ts` sends two messages when a tab is shown or hidden and at most
/// four when it changes page; each message is work for the server, and a script sending them as fast as it could kept a
/// core busy for as long as it liked.
const MESSAGES_PER_S: f64 = 20.0;
const MESSAGES_AT_ONCE: f64 = 40.0;
/// What a page's own messages ask for (a subscription, a tab shown again) is worked out at most this often; what they
/// ask for in between is answered together at the end of it. Being shown again reads now playing afresh.
const ANSWER_PAGE_EVERY: Duration = Duration::from_secs(1);

/// The page's messages as a bucket of [`MESSAGES_AT_ONCE`], filled at [`MESSAGES_PER_S`].
struct Pace {
    left: f64,
    at: Instant,
}

impl Pace {
    fn new() -> Pace {
        Pace { left: MESSAGES_AT_ONCE, at: Instant::now() }
    }

    /// Whether one more message may come now.
    fn allows(&mut self, now: Instant) -> bool {
        self.left = (self.left + now.saturating_duration_since(self.at).as_secs_f64() * MESSAGES_PER_S).min(MESSAGES_AT_ONCE);
        self.at = now;
        if self.left < 1.0 {
            return false;
        }
        self.left -= 1.0;
        true
    }
}

/// What a page's own messages asked for within [`ANSWER_PAGE_EVERY`] of the last answer to one: kept, and answered
/// together at the end of it.
#[derive(Default)]
struct Owed {
    topics: Vec<&'static str>,
    /// Whether any of it wants a fresh reading of now playing.
    fresh: bool,
    /// When what is kept is answered; `None` while nothing is.
    at: Option<tokio::time::Instant>,
    answered: Option<tokio::time::Instant>,
}

impl Owed {
    /// The page asked for `due` at `now`: whether it is answered now. If not, it is kept (`due` is emptied) until `at`.
    fn answer_now(&mut self, due: &mut Vec<&'static str>, fresh: bool, now: tokio::time::Instant) -> bool {
        match self.answered {
            Some(last) if now < last + ANSWER_PAGE_EVERY => {
                self.topics.append(due);
                self.fresh |= fresh;
                self.at.get_or_insert(last + ANSWER_PAGE_EVERY);
                false
            }
            _ => {
                self.answered = Some(now);
                true
            }
        }
    }

    /// The wait is over: what was kept, and whether it wants a fresh reading.
    fn take(&mut self) -> (Vec<&'static str>, bool) {
        self.at = None;
        (std::mem::take(&mut self.topics), std::mem::take(&mut self.fresh))
    }
}

/// What changed, by topic: a latest value, never a queue, so a slow page only ever gets the newest state.
pub struct Feed {
    /// Everybody's streams with groups marked, as the last change left them. Each connection narrows its own.
    now_playing: watch::Sender<Arc<Vec<Value>>>,
    downloads: watch::Sender<u64>,
    summary: watch::Sender<u64>,
    /// Somebody's access may have changed (a permission, a sign-out, a key, a users read): re-read yours now.
    auth: watch::Sender<u64>,
    /// How many times one person's or one key's connections were asked to look again, so a connection being made while
    /// its own were asked, before it held a seat to be told through, looks once it does.
    asked: std::sync::atomic::AtomicU64,
    pub seats: Seats,
    /// When a refusal was last logged, so a reconnecting script cannot flood the log.
    refused_logged: Mutex<Option<Instant>>,
    /// When a connection last gave way to a newer one, likewise.
    replaced_logged: Mutex<Option<Instant>>,
}

impl Default for Feed {
    fn default() -> Self {
        Feed {
            now_playing: watch::Sender::new(Arc::new(vec![])),
            downloads: watch::Sender::new(0),
            summary: watch::Sender::new(0),
            auth: watch::Sender::new(0),
            asked: Default::default(),
            seats: Seats::default(),
            refused_logged: Mutex::new(None),
            replaced_logged: Mutex::new(None),
        }
    }
}

impl Feed {
    /// Somebody's access may have changed: every open connection re-reads its own before it says anything more.
    pub fn recheck(&self) {
        self.auth.send_modify(|n| *n += 1);
    }

    /// One person's access may have changed (they signed in or out, their grants changed): their connections alone look.
    pub fn recheck_person(&self, user_id: &str) {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.seats.ask(|holder, _| holder == user_id);
    }

    /// A key was changed, rolled or revoked: the connections that came with it look, and nobody else.
    pub fn recheck_key(&self, key_id: i64) {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.seats.ask(|_, o| o.key == Some(key_id));
    }

    /// How many times access has been asked to be re-read, for the tests of who asks.
    #[cfg(test)]
    pub fn rechecks(&self) -> u64 {
        *self.auth.borrow()
    }

    fn bump(topic: &watch::Sender<u64>) {
        topic.send_modify(|n| *n += 1);
    }

    fn refused(&self, why: &str) {
        if Self::once_a_minute(&self.refused_logged) {
            tracing::warn!("live channel: refused a connection ({why}); further refusals this minute are not logged");
        }
    }

    fn noted(&self, what: &str) {
        if Self::once_a_minute(&self.replaced_logged) {
            tracing::info!("live channel: {what} (at most once a minute in this log)");
        }
    }

    fn once_a_minute(last: &Mutex<Option<Instant>>) -> bool {
        let mut last = last.lock().unwrap();
        let due = last.is_none_or(|t| t.elapsed() >= Duration::from_secs(60));
        if due {
            *last = Some(Instant::now());
        }
        due
    }
}

/// The one task that notices change: what the collector and the queue last wrote, read from memory once a second.
/// It asks Jellyfin, Sonarr and Radarr for nothing, and does nothing while no page is listening.
pub async fn run(app: App) {
    let mut course = Course::default();
    let (mut shown_shape, mut shown_keys, mut queue_at, mut collector) = (None, None, None, None);
    let mut tick = tokio::time::interval(LOOK_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let feed = &app.live_feed;
        if feed.seats.open() == 0 {
            // Nobody listening: the next connection is sent everything on subscribing anyway.
            (shown_shape, shown_keys, queue_at, collector) = (None, None, None, None);
            continue;
        }
        let now = crate::db::now();
        let marked = crate::stats::marked_live(&app).await;
        let sh = shape(&marked);
        if shown_shape != Some(sh) || course.moved(&marked, now) {
            course.set(&marked, now);
            shown_shape = Some(sh);
            let keys: Vec<String> = marked.iter().filter_map(|s| s["key"].as_str().map(str::to_string)).collect();
            // Somebody beginning or ending changes the status bar's count; a pause does not.
            if shown_keys.as_ref() != Some(&keys) {
                shown_keys = Some(keys);
                Feed::bump(&feed.summary);
            }
            feed.now_playing.send_replace(Arc::new(marked));
        }
        let at = app.downloads.read().unwrap().at;
        if queue_at != Some(at) {
            queue_at = Some(at);
            Feed::bump(&feed.downloads);
        }
        let c = app.collector.read().unwrap().clone();
        let state = (c.connected, c.socket_live, c.active_sessions);
        if collector != Some(state) {
            collector = Some(state);
            Feed::bump(&feed.summary);
        }
    }
}

// ---------------------------------------------------------------- one connection

/// A seat held for as long as its connection lives, given back however the connection ends, the upgrade failing
/// before it began included.
struct Seat {
    app: App,
    user_id: String,
    id: u64,
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.app.live_feed.seats.leave(&self.user_id, self.id);
    }
}

/// Which topics this person may have: with a key, those whose own GET it opens.
fn allowed(user: &AuthUser) -> Vec<&'static str> {
    let may = |t: &str| match t {
        "now_playing" => user.opens(Group::NowPlaying, Level::Read),
        "downloads" => user.perms.see_downloads && user.opens(Group::Downloads, Level::Read),
        _ => user.opens(Group::Statistics, Level::Read),
    };
    TOPICS.into_iter().filter(|t| may(t)).collect()
}

/// The channel's own door, which a connection knocks on again each time it looks at who it speaks for.
fn door() -> crate::auth::Door {
    crate::grants::route("GET", "/live")
}

/// `GET /api/live`: the upgrade. Checked like a write (the `Origin` must be ours, `X-Forwarded-Host` only behind a
/// trusted proxy), because a browser attaches the session cookie to a cross-site WebSocket as readily as to a page; then
/// the cookie or a `Bearer` key that opens at least one of the topics, never a key in the address.
pub async fn connect(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    uri: axum::http::Uri,
    headers: HeaderMap,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    if crate::api::another_site(&app, &headers, Some(peer.ip())) {
        app.live_feed.refused("another site's page");
        return ApiError::new(StatusCode::FORBIDDEN, crate::i18n::t("server.api.cross_site", &[])).into_response();
    }
    let ip = crate::auth::client_ip(&app, &headers, peer);
    let judged = crate::auth::judged_ip(&app, &headers, peer);
    // Before the credential is read, so a recheck sent while this connection is being made is one it hears.
    let auth = app.live_feed.auth.subscribe();
    let asked_before = app.live_feed.asked.load(std::sync::atomic::Ordering::SeqCst);
    let presented = match crate::auth::pick_credential(&headers, crate::auth::reached_by_https(&app, &headers)) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let user = match crate::auth::resolve_presented(presented.clone(), (Some(ip), judged), door(), &app).await {
        Ok(u) => u,
        Err(e) => return e.into_response(),
    };
    let ws = match ws {
        Ok(ws) => ws,
        Err(_) => return ApiError::new(StatusCode::UPGRADE_REQUIRED, "This address is a WebSocket").into_response(),
    };
    let ticket = app.live_feed.seats.take(&user.id, user.key_id());
    let seat = Seat { app: app.clone(), user_id: user.id.clone(), id: ticket.id };
    let (gone, asked) = (ticket.gone, ticket.recheck);
    // Somebody's connections were asked to look again while this one had no seat to hear it through: it looks once.
    if app.live_feed.asked.load(std::sync::atomic::Ordering::SeqCst) != asked_before {
        asked.notify_one();
    }
    // The upgrade's task is a new one: it is handed the request's language here, or every frame is in British English.
    // A WebSocket cannot carry a header of the page's own, so its tab says its language in the address (`?lang=`); the
    // cookie is every tab's, and another may have chosen since.
    let lang = uri.query().into_iter().flat_map(|q| q.split('&')).find_map(|kv| kv.strip_prefix("lang=")).and_then(crate::i18n::locale).unwrap_or_else(crate::i18n::current);
    bounded(ws).on_upgrade(move |socket| crate::i18n::speaking(lang, serve(app, socket, user, (presented, judged), seat, (gone, asked), auth)))
}

/// A page's messages held to [`MESSAGE_MAX`], and each frame too: a frame is read whole before its message is measured.
fn bounded(ws: WebSocketUpgrade) -> WebSocketUpgrade {
    ws.max_message_size(MESSAGE_MAX).max_frame_size(MESSAGE_MAX)
}

/// What one connection has asked for, and what it was last sent, so nothing is sent twice.
struct Tab {
    user: AuthUser,
    /// What it is sent: what it asked for that this person may have.
    topics: HashSet<&'static str>,
    /// What it asked for, allowed or not, so that a topic allowed again at a recheck is sent again.
    wanted: HashSet<&'static str>,
    visible: bool,
    sent: HashMap<&'static str, String>,
    /// Now playing's own measure of news (see [`Drawn`]); the other topics go by `sent`.
    drawn: Drawn,
}

impl Tab {
    /// This topic's answer for this person now: the very function its GET calls.
    async fn answer(&self, app: &App, topic: &str, marked: &[Value]) -> Option<Value> {
        match topic {
            "now_playing" => Some(crate::stats::now_playing_for(marked, &self.user)),
            "downloads" => Some(crate::downloads::answer(app, &self.user)),
            "summary" => crate::stats::summary_for(app, &self.user).await.inspect_err(|e| tracing::debug!("live channel: summary: {e:#}")).ok(),
            _ => None,
        }
    }

    /// The frame to send for a topic, or `None` when the page already has exactly this.
    async fn update(&mut self, app: &App, topic: &'static str, marked: &[Value]) -> Option<String> {
        if !self.topics.contains(topic) {
            return None;
        }
        let data = self.answer(app, topic, marked).await?;
        if topic == "now_playing" {
            let own = data["sessions"].as_array().map(Vec::as_slice).unwrap_or_default();
            let now = crate::db::now();
            if self.sent.contains_key(topic) && !self.drawn.news(own, now) {
                return None;
            }
            self.drawn.set(own, now);
        }
        let f = frame(topic, &data);
        (self.sent.get(topic) != Some(&f)).then(|| {
            self.sent.insert(topic, f.clone());
            f
        })
    }

    /// The page asks for topics: answers those it gets and those this person may not have. Each is remembered as asked for.
    fn subscribe(&mut self, asked: &[String]) -> (Vec<&'static str>, Vec<&'static str>) {
        let may = allowed(&self.user);
        let (mut granted, mut denied) = (vec![], vec![]);
        for t in TOPICS.into_iter().filter(|t| asked.iter().any(|x| x == t)) {
            self.wanted.insert(t);
            if may.contains(&t) {
                self.topics.insert(t);
                self.resend(t); // the whole state on subscribing, whatever was sent before
                granted.push(t);
            } else {
                denied.push(t);
            }
        }
        (granted, denied)
    }

    fn unsubscribe(&mut self, asked: &[String]) {
        self.topics.retain(|t| !asked.iter().any(|x| x == t));
        self.wanted.retain(|t| !asked.iter().any(|x| x == t));
    }

    /// The person as just read again: answers the topics they lost and the ones asked for that they have again.
    fn reread(&mut self, user: AuthUser) -> (Vec<&'static str>, Vec<&'static str>) {
        let may = allowed(&user);
        self.user = user;
        let mut lost: Vec<&'static str> = self.topics.iter().copied().filter(|t| !may.contains(t)).collect();
        let mut regained: Vec<&'static str> = self.wanted.iter().copied().filter(|t| may.contains(t) && !self.topics.contains(t)).collect();
        lost.sort_unstable();
        regained.sort_unstable();
        for t in &lost {
            self.topics.remove(t);
        }
        for &t in &regained {
            self.topics.insert(t);
            self.resend(t);
        }
        (lost, regained)
    }

    /// Send this topic whole the next time round, whatever was sent before: a new subscription, or a tab shown again
    /// whose clocks ran slow while it was hidden (a browser throttles a hidden tab's timers to once a minute).
    fn resend(&mut self, topic: &'static str) {
        self.sent.remove(topic);
    }
}

/// Send one message, or give up after [`SEND_WITHIN`]: false means the connection is done.
async fn send(socket: &mut WebSocket, msg: Message) -> bool {
    matches!(tokio::time::timeout(SEND_WITHIN, socket.send(msg)).await, Ok(Ok(())))
}

async fn serve(app: App, mut socket: WebSocket, user: AuthUser, (presented, judged): (Presented, Option<std::net::IpAddr>), _seat: Seat, (gone, asked): (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>), mut auth: watch::Receiver<u64>) {
    let feed = &app.live_feed;
    let (mut np, mut dl, mut sum) = (feed.now_playing.subscribe(), feed.downloads.subscribe(), feed.summary.subscribe());
    let mut tab = Tab { topics: HashSet::new(), wanted: HashSet::new(), visible: false, sent: HashMap::new(), drawn: Drawn::default(), user };
    let hello = json!({ "type": "hello", "v": FRAME_V, "topics": allowed(&tab.user) }).to_string();
    if !send(&mut socket, Message::Text(hello.into())).await {
        return;
    }
    let every = |d: Duration| {
        let mut i = tokio::time::interval_at(tokio::time::Instant::now() + d, d);
        i.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        i
    };
    let (mut ping, mut resolve, mut backstop, mut stamp) = (every(PING_EVERY), every(RESOLVE_EVERY), every(SUMMARY_EVERY), every(STAMP_EVERY));
    let mut heard = Instant::now();
    let mut pace = Pace::new();
    let mut owed = Owed::default();
    let catch_up = tokio::time::sleep(Duration::ZERO);
    tokio::pin!(catch_up);
    loop {
        // What to send this time round, worked out after the select so the socket is free to send it.
        let mut due: Vec<&'static str> = vec![];
        let (mut recheck, mut fresh, mut by_page) = (false, false, false);
        tokio::select! {
            msg = socket.recv() => {
                let Some(Ok(msg)) = msg else { break };
                heard = Instant::now();
                if !pace.allows(heard) {
                    app.live_feed.noted("a page sent messages faster than any page does and was closed");
                    let bye = CloseFrame { code: CLOSE_TOO_FAST, reason: "too many messages".into() };
                    let _ = send(&mut socket, Message::Close(Some(bye))).await;
                    break;
                }
                match msg {
                    Message::Close(_) => break,
                    Message::Text(text) => match serde_json::from_str::<ClientMsg>(&text) {
                        Ok(ClientMsg::Subscribe { topics }) => {
                            let (granted, denied) = tab.subscribe(&topics);
                            fresh |= !granted.is_empty();
                            by_page = true;
                            due.extend(granted);
                            for t in denied {
                                let denied = json!({ "type": "denied", "v": FRAME_V, "topic": t }).to_string();
                                if !send(&mut socket, Message::Text(denied.into())).await {
                                    return;
                                }
                            }
                            if stamps(tab.topics.contains("downloads"), tab.visible) {
                                crate::downloads::watched(&app, crate::db::now());
                            }
                        }
                        Ok(ClientMsg::Unsubscribe { topics }) => tab.unsubscribe(&topics),
                        Ok(ClientMsg::Ping) => {
                            let pong = json!({ "type": "pong", "v": FRAME_V }).to_string();
                            if !send(&mut socket, Message::Text(pong.into())).await {
                                return;
                            }
                        }
                        Ok(ClientMsg::Visible { visible }) => {
                            if visible && !tab.visible {
                                if tab.topics.contains("now_playing") {
                                    tab.resend("now_playing");
                                    // From a fresh reading: the value last pushed to everybody keeps the positions the
                                    // plays had when something last changed, and a steady play is never pushed again.
                                    fresh = true;
                                }
                                due.extend(["now_playing", "summary"]);
                                by_page = true;
                            }
                            tab.visible = visible;
                            if stamps(tab.topics.contains("downloads"), tab.visible) {
                                crate::downloads::watched(&app, crate::db::now());
                            }
                        }
                        Err(_) => {}
                    },
                    _ => {}
                }
            }
            _ = &mut catch_up, if owed.at.is_some() => {
                let (kept, kept_fresh) = owed.take();
                due.extend(kept);
                fresh = kept_fresh;
                by_page = true;
            }
            Ok(()) = np.changed() => due.push("now_playing"),
            Ok(()) = dl.changed() => due.push("downloads"),
            Ok(()) = sum.changed() => due.push("summary"),
            Ok(()) = auth.changed() => recheck = true,
            _ = asked.notified() => recheck = true,
            _ = resolve.tick() => recheck = true,
            // A hidden tab shows no status bar: it is asked again when it is shown.
            _ = backstop.tick() => if tab.visible { due.push("summary") },
            _ = stamp.tick() => {
                if stamps(tab.topics.contains("downloads"), tab.visible) {
                    crate::downloads::watched(&app, crate::db::now());
                }
            }
            _ = gone.notified() => {
                app.live_feed.noted("one person's oldest connection gave way to a newer one");
                let bye = CloseFrame { code: CLOSE_REPLACED, reason: "a newer tab took this seat".into() };
                let _ = send(&mut socket, Message::Close(Some(bye))).await;
                break;
            }
            _ = ping.tick() => {
                if heard.elapsed() > SILENT_FOR || !send(&mut socket, Message::Ping(Default::default())).await {
                    break;
                }
            }
        }
        if recheck {
            match crate::auth::resolve_presented(presented.clone(), (tab.user.ip, judged), door(), &app).await {
                Ok(user) => {
                    let before = tab.user.perms;
                    let (lost, regained) = tab.reread(user);
                    fresh |= !regained.is_empty();
                    due.extend(regained);
                    for t in lost {
                        let denied = json!({ "type": "denied", "v": FRAME_V, "topic": t }).to_string();
                        if !send(&mut socket, Message::Text(denied.into())).await {
                            return;
                        }
                    }
                    // What this person may see may have changed: every answer again, sent only where it differs. The
                    // same grants answer the same, so the half-minute re-read costs nothing more when nothing changed.
                    if before != tab.user.perms {
                        due.extend(TOPICS);
                        fresh = true;
                    }
                }
                Err(e) if e.0.is_server_error() => tracing::debug!("live channel: could not re-read a connection's user: {}", e.1),
                _ => {
                    let bye = CloseFrame { code: CLOSE_SIGNED_OUT, reason: "signed out".into() };
                    let _ = send(&mut socket, Message::Close(Some(bye))).await;
                    break;
                }
            }
        }
        // What the page asked for again within a second of the last time waits for the end of that second. A message
        // that asks for nothing it is subscribed to (a tab shown before it subscribed) is no work, and does not count.
        if by_page && due.iter().any(|t| tab.topics.contains(t)) {
            let waiting = owed.at;
            if !owed.answer_now(&mut due, fresh, tokio::time::Instant::now()) {
                if let (None, Some(at)) = (waiting, owed.at) {
                    catch_up.as_mut().reset(at);
                }
                continue;
            }
        }
        // A subscription or a re-read is answered from a fresh reading: while nobody listened the watcher kept nothing.
        // Otherwise the watcher's value is read without marking it seen: `changed()` marks what it wakes for, and a
        // value marked here, on a pass that woke for something else, was never sent. Somebody beginning or ending
        // announces now playing and the status bar in one instant, and a page that took the status bar first lost the
        // play until the next change.
        let marked = if fresh {
            if due.contains(&"now_playing") {
                np.borrow_and_update();
            }
            Arc::new(crate::stats::marked_live(&app).await)
        } else {
            np.borrow().clone()
        };
        due.sort_unstable();
        due.dedup();
        for topic in due {
            if let Some(f) = tab.update(&app, topic, &marked).await
                && !send(&mut socket, Message::Text(f.into())).await
            {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(see_downloads: bool) -> Tab {
        let perms = crate::auth::Perms { see_downloads, ..Default::default() };
        let user = AuthUser { id: "u1".into(), name: "alice".into(), is_admin: false, perms, credential: Default::default(), ip: None };
        Tab { user, topics: HashSet::new(), wanted: HashSet::new(), visible: true, sent: HashMap::new(), drawn: Drawn::default() }
    }

    /// A topic is the page's for as long as the page asked for it, not only while it was allowed: taken away at a
    /// recheck (the grant withdrawn) and allowed again later (given back), it is sent again. It was dropped for good,
    /// and the page stood still until it was reloaded.
    #[test]
    fn a_topic_taken_away_comes_back_when_it_is_allowed_again() {
        let mut t = tab(true);
        assert_eq!(t.subscribe(&["downloads".into(), "summary".into()]), (vec!["downloads", "summary"], vec![]));
        t.sent.insert("downloads", "old".into());
        assert_eq!(t.reread(tab(false).user), (vec!["downloads"], vec![]));
        assert!(!t.topics.contains("downloads"));
        assert_eq!(t.reread(tab(true).user), (vec![], vec!["downloads"]));
        assert!(t.topics.contains("downloads") && !t.sent.contains_key("downloads"), "sent whole again");
        // Denied when asked for, it comes once allowed; a topic the page let go of does not.
        let mut t = tab(false);
        assert_eq!(t.subscribe(&["downloads".into()]), (vec![], vec!["downloads"]));
        assert_eq!(t.reread(tab(true).user).1, vec!["downloads"]);
        t.unsubscribe(&["downloads".into()]);
        t.reread(tab(false).user);
        assert_eq!(t.reread(tab(true).user).1, Vec::<&str>::new());
    }

    /// With a key, each topic is the permission its own GET takes; the channel is no way round the table.
    #[test]
    fn a_key_hears_the_topics_it_opens() {
        use crate::auth::{Credential, Perms};
        use crate::grants::{Grants, KeyGrant};
        let with = |names: &[&str], perms: Perms| {
            let credential = Credential::Key { id: 1, grant: KeyGrant { can: Grants::parse(names.iter().copied()).unwrap(), everyone: true } };
            allowed(&AuthUser { perms, credential, ..tab(false).user })
        };
        assert_eq!(with(&["now_playing:read"], Perms::ALL), ["now_playing"]);
        assert_eq!(with(&["statistics:read"], Perms::ALL), ["summary"]);
        assert_eq!(with(&["downloads:read"], Perms::ALL), ["downloads"]);
        assert_eq!(with(&["downloads:read", "now_playing:read"], Perms::default()), ["now_playing"], "its maker may not see downloads");
        assert_eq!(with(&["activity:read"], Perms::ALL), Vec::<&str>::new());
        assert_eq!(allowed(&tab(true).user), TOPICS, "a session goes by its person alone");
        assert!(door().is_some());
        // A key changed while it listens: what it lost is taken away, what it was given is sent.
        let mut t = tab(true);
        t.subscribe(&["now_playing".into(), "summary".into()]);
        let only = |name: &str| AuthUser { credential: Credential::Key { id: 1, grant: KeyGrant { can: Grants::parse([name]).unwrap(), everyone: true } }, ..tab(true).user };
        assert_eq!(t.reread(only("statistics:read")), (vec!["now_playing"], vec![]));
        assert_eq!(t.reread(only("now_playing:read")), (vec!["summary"], vec!["now_playing"]));
    }

    /// A page sends four kinds of short message, so a frame is held to what a message may be: the frame limit was left
    /// at 16 MB, and a frame is read whole before a message is measured, 16 MB a connection, twenty connections a person.
    #[tokio::test]
    async fn a_frame_is_held_to_what_a_message_may_be() {
        use axum::extract::FromRequestParts;
        let mut req = axum::http::Request::builder()
            .uri("/api/live")
            .header("connection", "upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .body(axum::body::Body::empty())
            .unwrap();
        let on = hyper::upgrade::on(&mut req);
        let (mut parts, _) = req.into_parts();
        parts.extensions.insert(on);
        let ws = WebSocketUpgrade::from_request_parts(&mut parts, &()).await.unwrap();
        let config = format!("{:?}", bounded(ws));
        assert!(config.contains(&format!("max_message_size: Some({MESSAGE_MAX})")), "{config}");
        assert!(config.contains(&format!("max_frame_size: Some({MESSAGE_MAX})")), "{config}");
    }

    fn stream(key: &str, pos: i64) -> Value {
        json!({ "key": key, "user_id": "u1", "user_name": "alice", "item_id": "i1", "item_name": "Big Buck Bunny", "position_s": pos,
                "watched_s": pos, "is_paused": false, "play_method": "DirectPlay", "audio": "AAC 2.0", "subtitle": null,
                "transcode": { "video_codec": "h264", "progress": 0.1 } })
    }

    /// A page is sent now playing when what *it* shows changed: its own streams' cards or clocks. Somebody else's pause
    /// moves the server's picture, and must not reach a person who sees only their own streams, even as a frame with
    /// nothing new in it: when frames arrive would say when other people press play.
    #[test]
    fn a_page_hears_of_now_playing_only_when_its_own_answer_changed() {
        let mut drawn = Drawn::default();
        let mine = [stream("k1", 100)];
        assert!(drawn.news(&mine, 1_000), "nothing drawn yet");
        drawn.set(&mine, 1_000);
        assert!(!drawn.news(&[stream("k1", 110)], 1_010), "ten seconds on, on course");
        assert!(drawn.news(&[stream("k1", 400)], 1_010), "a seek");
        let mut paused = stream("k1", 110);
        paused["is_paused"] = json!(true);
        assert!(drawn.news(&[paused], 1_010), "a pause");
        assert!(drawn.news(&[], 1_010), "it ended");
        assert!(drawn.news(&[stream("k1", 110), stream("k2", 5)], 1_010), "another of one's own began");
    }

    #[test]
    fn the_shape_ignores_only_what_moves_every_second() {
        let a = shape(&[stream("k1", 100)]);
        let mut later = stream("k1", 101);
        later["watched_s"] = json!(101);
        later["transcode"]["progress"] = json!(0.2);
        assert_eq!(shape(&[later]), a, "a second later is the same card");

        for (field, value) in [("is_paused", json!(true)), ("item_id", json!("i2")), ("play_method", json!("Transcode")), ("audio", json!("AC3 5.1")),
                               ("subtitle", json!("English")), ("group", json!({ "size": 2, "with": [{ "user_id": "u2", "user_name": "bob" }] }))] {
            let mut changed = stream("k1", 100);
            changed[field] = value;
            assert_ne!(shape(&[changed]), a, "{field} is news");
        }
        assert_ne!(shape(&[stream("k1", 100), stream("k2", 5)]), a, "somebody else began");
        assert_ne!(shape(&[]), a, "it ended");
    }

    #[test]
    fn a_position_is_news_only_off_the_course_the_page_counts_along() {
        let playing = Shown { pos: 100, at: 1_000, paused: false };
        assert!(!off_course(&playing, 110, 1_010), "on course");
        assert!(!off_course(&playing, 100, 1_010), "a report ten seconds old is reporting lag, not a seek");
        assert!(!off_course(&playing, 113, 1_010), "a little ahead is rounding");
        assert!(off_course(&playing, 114, 1_010), "further ahead is a skip forward");
        assert!(off_course(&playing, 94, 1_010), "a rewind");
        let paused = Shown { paused: true, ..playing };
        assert!(!off_course(&paused, 100, 1_300), "a paused clock stays put however long");
        assert!(off_course(&paused, 400, 1_300), "scrubbing while paused");
    }

    #[test]
    fn the_course_follows_what_was_last_pushed() {
        let mut course = Course::default();
        course.set(&[stream("k1", 100)], 1_000);
        assert!(!course.moved(&[stream("k1", 105)], 1_005));
        assert!(course.moved(&[stream("k1", 600)], 1_005), "a seek");
        assert!(!course.moved(&[stream("k2", 600)], 1_005), "a stream never pushed is a new shape, not a seek");
        course.set(&[stream("k1", 600)], 1_005);
        assert!(!course.moved(&[stream("k1", 605)], 1_010), "the new course");
    }

    /// A page that is sent a stream still on its course keeps counting from where it was (`play-clock.ts`), so the course
    /// is not begun again either: somebody else's pause, again and again, hid a drift that grew past what a page allows.
    #[test]
    fn a_push_for_another_stream_does_not_hide_this_ones_drift() {
        let mut course = Course::default();
        course.set(&[stream("k1", 100), stream("k2", 5)], 1_000);
        course.set(&[stream("k1", 112), stream("k2", 500)], 1_010);
        assert!(!course.moved(&[stream("k1", 122), stream("k2", 510)], 1_020), "two seconds ahead, and the seek is known");
        assert!(course.moved(&[stream("k1", 124), stream("k2", 510)], 1_020), "four seconds ahead of the clock the page runs");
        let mut paused = stream("k1", 112);
        paused["is_paused"] = json!(true);
        course.set(&[paused.clone()], 1_010);
        assert!(!course.moved(&[paused], 1_300), "a pause stops the clock where it is");
    }

    #[test]
    fn only_a_visible_subscribed_tab_vouches_for_somebody_watching_the_queue() {
        assert!(stamps(true, true));
        assert!(!stamps(true, false), "a hidden tab, like visibleOnly's paused poll");
        assert!(!stamps(false, true), "a page that does not show the queue");
        assert!(!stamps(false, false));
    }

    #[test]
    fn a_page_speaks_four_kinds_of_message_and_nothing_else() {
        let read = |s: &str| serde_json::from_str::<ClientMsg>(s).ok();
        assert_eq!(read(r#"{"type":"subscribe","topics":["now_playing","summary"]}"#), Some(ClientMsg::Subscribe { topics: vec!["now_playing".into(), "summary".into()] }));
        assert_eq!(read(r#"{"type":"unsubscribe","topics":["downloads"]}"#), Some(ClientMsg::Unsubscribe { topics: vec!["downloads".into()] }));
        assert_eq!(read(r#"{"type":"visible","visible":false}"#), Some(ClientMsg::Visible { visible: false }));
        assert_eq!(read(r#"{"type":"ping"}"#), Some(ClientMsg::Ping));
        assert_eq!(read(r#"{"type":"delete_everything"}"#), None);
        assert_eq!(read("not json"), None);
    }

    #[test]
    fn a_frame_is_the_topic_its_version_and_the_get_body() {
        let f: Value = serde_json::from_str(&frame("summary", &json!({ "plays_total": 3 }))).unwrap();
        assert_eq!(f, json!({ "type": "summary", "v": 1, "data": { "plays_total": 3 } }));
    }

    /// Whose access changed is known where it changed: one person signing out or in, one key revoked. Only their
    /// connections read their access again; everybody's did, each time, and a loop of one's own sign-ins or of keys made
    /// and revoked made every open tab on the server ask the database again.
    #[tokio::test]
    async fn only_the_connections_a_change_concerns_look_again() {
        let feed = Feed::default();
        let asked = |t: &Ticket| {
            let t = t.recheck.clone();
            async move { tokio::time::timeout(std::time::Duration::from_millis(20), t.notified()).await.is_ok() }
        };
        let (alice, alice_key, bob) = (feed.seats.take("u1", None), feed.seats.take("u1", Some(7)), feed.seats.take("u2", Some(8)));
        let everybody = feed.rechecks();
        feed.recheck_person("u1");
        assert!(asked(&alice).await && asked(&alice_key).await, "every one of alice's connections, her key's too");
        assert!(!asked(&bob).await, "bob's access did not change");
        feed.recheck_key(8);
        assert!(asked(&bob).await, "the connection that came with the key");
        assert!(!asked(&alice).await && !asked(&alice_key).await, "another key");
        assert_eq!(feed.rechecks(), everybody, "nobody else was asked");
    }

    #[tokio::test]
    async fn the_oldest_connection_gives_way_to_the_twenty_first_and_a_closed_one_frees_its_seat() {
        let seats = Seats::default();
        let gone = |t: &Ticket| {
            let t = t.gone.clone();
            async move { tokio::time::timeout(std::time::Duration::from_millis(20), t.notified()).await.is_ok() }
        };
        let tickets: Vec<Ticket> = (0..PER_PERSON).map(|_| seats.take("u1", None)).collect();
        assert_eq!(seats.open(), PER_PERSON);
        let newest = seats.take("u1", None);
        assert!(gone(&tickets[0]).await, "the oldest is told to go");
        assert!(!gone(&tickets[1]).await && !gone(&newest).await, "and nobody else");
        assert_eq!(seats.open(), PER_PERSON, "still twenty");
        let other = seats.take("u2", None);
        assert!(!gone(&tickets[1]).await, "somebody else's connection costs alice nothing");
        seats.leave("u1", tickets[0].id); // the one told to go, closing: already given up, nothing changes
        assert_eq!(seats.open(), PER_PERSON + 1);
        for t in tickets.iter().skip(1).chain([&newest]) {
            seats.leave("u1", t.id);
        }
        seats.leave("u2", other.id);
        assert_eq!(seats.open(), 0, "every seat given back: nothing left behind");
    }

    /// The upgrade is checked like a write, and by the very same reading of the request: what a proxy may vouch for, the
    /// scheme, the public address. Gathered once for each, the two could come to differ, and the upgrade said its
    /// refusal in English whatever the page read.
    #[tokio::test]
    async fn the_live_upgrade_and_a_write_are_judged_by_the_same_headers() {
        use axum::extract::FromRequestParts;
        let mut app = crate::state::test_app();
        Arc::get_mut(&mut app).unwrap().trust_proxy = crate::auth::Proxies::parse("10.0.0.2").unwrap();
        let (proxy, stranger): (SocketAddr, SocketAddr) = ("10.0.0.2:40000".parse().unwrap(), "203.0.113.7:40000".parse().unwrap());
        let us = "finstats.example";
        // The headers sent, who sent them, the public address in Settings, and whether that is another site's page.
        type Sent<'a> = &'a [(&'a str, &'a str)];
        let cases: [(Sent, SocketAddr, &str, bool); 8] = [
            (&[("origin", "https://finstats.example"), ("host", us)], stranger, "", false),
            (&[("origin", "https://evil.example"), ("host", us)], stranger, "", true),
            (&[("origin", "https://evil.example"), ("host", us), ("x-forwarded-host", "evil.example")], stranger, "", true),
            (&[("origin", "https://finstats.example"), ("host", "127.0.0.1:8080"), ("x-forwarded-host", us)], proxy, "", false),
            (&[("origin", "https://finstats.example"), ("host", "127.0.0.1:8080"), ("x-forwarded-host", us)], stranger, "", true),
            (&[("origin", "http://finstats.example"), ("host", us), ("x-forwarded-proto", "https")], proxy, "", true),
            (&[("origin", "http://finstats.example"), ("host", us), ("x-forwarded-proto", "https")], stranger, "", false),
            (&[("origin", "http://finstats.example"), ("host", us)], stranger, "https://finstats.example/", true),
        ];
        for (sent, peer, public_url, another_site) in cases {
            app.settings.write().unwrap().public_url = public_url.into();
            let request = || {
                let mut req = axum::http::Request::builder().method("POST").uri("/api/live");
                for (name, value) in sent {
                    req = req.header(*name, *value);
                }
                let mut req = req.body(axum::body::Body::empty()).unwrap();
                req.extensions_mut().insert(ConnectInfo(peer));
                req
            };
            assert_eq!(crate::api::from_another_site(&app, &request()), another_site, "a write: {sent:?} from {peer}");
            let (mut parts, _) = request().into_parts();
            let no_upgrade = WebSocketUpgrade::from_request_parts(&mut parts, &()).await;
            let answer = crate::i18n::speaking("nb-NO", connect(State(app.clone()), ConnectInfo(peer), "/api/live".parse().unwrap(), parts.headers.clone(), no_upgrade)).await;
            assert_eq!(answer.status() == StatusCode::FORBIDDEN, another_site, "the upgrade: {sent:?} from {peer}: {}", answer.status());
            if another_site {
                let said: Value = serde_json::from_slice(&axum::body::to_bytes(answer.into_body(), 4096).await.unwrap()).unwrap();
                assert_eq!(said["error"], crate::i18n::say("nb-NO", "server.api.cross_site", &[]), "refused in the words a write is refused in");
            }
        }
    }

    type Client = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

    /// A live connection for alice, handed over as `connect` hands one over, past its hello.
    async fn alice_live() -> Client {
        use futures_util::StreamExt;
        let app = crate::state::test_app();
        let route = axum::Router::new().route(
            "/ws",
            axum::routing::get(move |ws: WebSocketUpgrade| {
                let app = app.clone();
                async move {
                    let user = tab(false).user;
                    let ticket = app.live_feed.seats.take(&user.id, None);
                    let seat = Seat { app: app.clone(), user_id: user.id.clone(), id: ticket.id };
                    let auth = app.live_feed.auth.subscribe();
                    let presented = (crate::auth::Presented::Cookie("session".into()), None);
                    bounded(ws).on_upgrade(move |socket| serve(app, socket, user, presented, seat, (ticket.gone, ticket.recheck), auth))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, route).await });
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws")).await.unwrap();
        let hello = ws.next().await.unwrap().unwrap();
        assert!(hello.to_text().unwrap().contains("hello"), "{hello:?}");
        ws
    }

    async fn say(ws: &mut Client, msg: Value) {
        use futures_util::SinkExt;
        ws.send(tokio_tungstenite::tungstenite::Message::text(msg.to_string())).await.unwrap();
    }

    /// What the server says for `within`: its frames' types, and the close code if it closed.
    async fn heard(ws: &mut Client, within: Duration) -> (Vec<String>, Option<u16>) {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message as M;
        let until = tokio::time::Instant::now() + within;
        let mut types = vec![];
        loop {
            match tokio::time::timeout_at(until, ws.next()).await {
                Err(_) | Ok(None) | Ok(Some(Err(_))) => return (types, None),
                Ok(Some(Ok(M::Close(frame)))) => return (types, Some(frame.map_or(1005, |f| u16::from(f.code)))),
                Ok(Some(Ok(M::Text(t)))) => types.push(serde_json::from_str::<Value>(&t).unwrap()["type"].as_str().unwrap_or_default().to_string()),
                Ok(Some(Ok(_))) => {}
            }
        }
    }

    /// A page sends a few messages when it is shown or changes page. One sending far faster than any page does is
    /// closed with 1008: each message was work for the server, and a script sending them as fast as it could kept a
    /// core busy for as long as it liked.
    #[tokio::test]
    async fn a_page_sending_faster_than_any_page_does_is_closed() {
        let mut ws = alice_live().await;
        for _ in 0..200 {
            say(&mut ws, json!({ "type": "ping" })).await;
        }
        let (_, closed) = heard(&mut ws, Duration::from_secs(3)).await;
        assert_eq!(closed, Some(1008), "two hundred messages at once were all answered");
    }

    /// Whether the server sends `times` frames of this type before it closes, waiting as long as a slow machine may need.
    async fn hears(ws: &mut Client, wanted: &str, times: usize) -> bool {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message as M;
        let until = tokio::time::Instant::now() + Duration::from_secs(30);
        let mut got = 0;
        while got < times {
            match tokio::time::timeout_at(until, ws.next()).await {
                Err(_) | Ok(None) | Ok(Some(Err(_))) | Ok(Some(Ok(M::Close(_)))) => return false,
                Ok(Some(Ok(M::Text(t)))) if serde_json::from_str::<Value>(&t).unwrap()["type"] == wanted => got += 1,
                Ok(Some(Ok(_))) => {}
            }
        }
        true
    }

    /// What a page may send: forty messages at once, and twenty a second after that, however long it was quiet before.
    #[test]
    fn pace_allows_a_burst_of_forty_then_twenty_a_second() {
        let t0 = Instant::now();
        let mut pace = Pace { left: MESSAGES_AT_ONCE, at: t0 };
        assert!((0..40).all(|_| pace.allows(t0)), "forty at once");
        assert!(!pace.allows(t0), "a forty-first in the same instant");
        let a_second_on = t0 + Duration::from_secs(1);
        assert_eq!((0..40).filter(|_| pace.allows(a_second_on)).count(), 20, "twenty more a second later");
        let an_hour_on = a_second_on + Duration::from_secs(3600);
        assert_eq!((0..100).filter(|_| pace.allows(an_hour_on)).count(), 40, "a quiet hour saves up no more than forty");
    }

    /// The real page is never cut off: shown, subscribed, then changing page four times a second (two topics given up,
    /// two taken) and hidden and shown again between, for three seconds. On the clock of the messages themselves: timed
    /// by the machine the test ran on, one that stalled for a second made a burst of them.
    #[test]
    fn a_page_used_as_people_use_it_is_within_the_pace() {
        let t0 = Instant::now();
        let mut pace = Pace { left: MESSAGES_AT_ONCE, at: t0 };
        assert!(pace.allows(t0) && pace.allows(t0), "shown, subscribed");
        for round in 0..12u32 {
            let at = t0 + Duration::from_millis(250) * round;
            assert!((0..7).all(|_| pace.allows(at)), "a page used as people use it was held back in round {round}");
        }
    }

    /// And over a real socket every kind of message a page sends is taken, none of them closing it: fewer than the
    /// forty a page may send at once, so no stall of the machine makes them a burst.
    #[tokio::test]
    async fn a_page_used_as_people_use_it_is_never_cut_off() {
        let mut ws = alice_live().await;
        say(&mut ws, json!({ "type": "visible", "visible": true })).await;
        say(&mut ws, json!({ "type": "subscribe", "topics": ["summary", "now_playing"] })).await;
        for _ in 0..5 {
            say(&mut ws, json!({ "type": "unsubscribe", "topics": ["now_playing"] })).await;
            say(&mut ws, json!({ "type": "unsubscribe", "topics": ["downloads"] })).await;
            say(&mut ws, json!({ "type": "subscribe", "topics": ["now_playing"] })).await;
            say(&mut ws, json!({ "type": "subscribe", "topics": ["downloads"] })).await;
            say(&mut ws, json!({ "type": "visible", "visible": false })).await;
            say(&mut ws, json!({ "type": "visible", "visible": true })).await;
            say(&mut ws, json!({ "type": "ping" })).await;
        }
        assert!(hears(&mut ws, "pong", 5).await, "a page used as people use it was closed before its last message was read");
    }

    /// Being shown again reads now playing afresh, which is the costliest thing a page can ask for: a tab hidden and
    /// shown over and over is answered from a fresh reading at most once a second, the last state always sent.
    #[test]
    fn a_tab_shown_over_and_over_reads_afresh_at_most_once_a_second() {
        let (t0, ms) = (tokio::time::Instant::now(), Duration::from_millis);
        let mut owed = Owed::default();
        assert!(owed.answer_now(&mut vec!["now_playing"], true, t0), "the first is answered at once");
        for shown in 1..=5 {
            let mut due = vec!["now_playing", "summary"];
            assert!(!owed.answer_now(&mut due, shown == 1, t0 + ms(100) * shown), "shown again {shown} tenths of a second later, and read afresh");
            assert!(due.is_empty(), "what is kept is not also sent now");
        }
        assert_eq!(owed.at, Some(t0 + ANSWER_PAGE_EVERY), "one answer, at the end of the second the first began");
        let (mut kept, fresh) = owed.take();
        assert!(fresh, "one of them wanted a fresh reading, so the answer is from one");
        assert!(kept.contains(&"now_playing") && kept.contains(&"summary"), "the last state is always sent: {kept:?}");
        assert!(owed.answer_now(&mut kept, fresh, t0 + ANSWER_PAGE_EVERY), "the kept answer is given when its time comes");
        assert_eq!(owed.at, None);
        assert!(!owed.answer_now(&mut vec!["now_playing"], true, t0 + ANSWER_PAGE_EVERY + ms(999)), "and the second after it is held the same way");
        assert_eq!(owed.at, Some(t0 + ANSWER_PAGE_EVERY * 2));
        assert!(owed.answer_now(&mut vec!["now_playing"], true, t0 + ANSWER_PAGE_EVERY * 4), "a page that waited is answered at once");
    }

    /// Over a real socket: a tab shown over and over is not closed, and is sent now playing again after it.
    #[tokio::test]
    async fn a_tab_shown_over_and_over_is_answered_and_not_closed() {
        let mut ws = alice_live().await;
        say(&mut ws, json!({ "type": "visible", "visible": true })).await;
        say(&mut ws, json!({ "type": "subscribe", "topics": ["now_playing"] })).await;
        assert!(hears(&mut ws, "now_playing", 1).await, "a subscription was not answered");
        for _ in 0..5 {
            say(&mut ws, json!({ "type": "visible", "visible": false })).await;
            say(&mut ws, json!({ "type": "visible", "visible": true })).await;
        }
        assert!(hears(&mut ws, "now_playing", 1).await, "shown again, and not sent now playing again");
    }
}
