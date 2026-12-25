use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use anyhow::Result;
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::i18n;
use crate::db::{self, Db};
use crate::jellyfin::Jellyfin;

pub type App = Arc<AppState>;

pub struct AppState {
    pub db: Db,
    pub data_dir: PathBuf,
    pub http: reqwest::Client,
    pub device_id: String,
    pub trust_proxy: crate::auth::Proxies,
    pub config: RwLock<Option<JfConfig>>,
    pub settings: RwLock<Settings>,
    /// Held by whoever is changing the settings, from reading them to publishing the result (`update_settings`).
    pub settings_write: Arc<tokio::sync::Mutex<()>>,
    pub tasks: Tasks,
    pub live: RwLock<Vec<Value>>,
    pub collector: RwLock<CollectorStatus>,
    /// What signing in keeps between requests: the limiter, how long Jellyfin takes to refuse, which is not answering.
    pub sign_ins: crate::auth::SignIns,
    /// The Quick Connect codes being waited on, in memory only.
    pub quick_connect: crate::quick_connect::QuickConnect,
    /// A fresh install's one-time setup code (`auth::new_setup_code`): written to the log at start, asked for by the
    /// wizard. `None` once FinStats knows its Jellyfin.
    pub setup_code: Option<String>,
    /// The geolocation database, when there is one.
    pub geo: crate::geo::Geo,
    /// Connections to Sonarr, Radarr and Seerr: the list and how each is doing. Loops read these, never the
    /// database.
    pub services: RwLock<Arc<Vec<Arc<crate::services::Service>>>>,
    pub service_health: RwLock<HashMap<i64, crate::services::Health>>,
    /// Their own HTTP clients: no redirect is ever followed with a key in hand.
    pub services_http: crate::services::Http,
    /// What is downloading right now, and who wished for it: in memory only, worthless a minute later.
    pub downloads: RwLock<Arc<crate::downloads::Snapshot>>,
    pub wishes: RwLock<Arc<crate::downloads::Wishes>>,
    /// Jellyfin's own scheduled tasks as they were last read, and how far each running one had moved:
    /// the only way to time a run, since Jellyfin says a percentage and never when it started.
    pub jf_jobs: Mutex<crate::jobs::Watch>,
    /// Where FinStats may send what it finds, read into memory so that `notify::raise` can be called
    /// from inside a transaction; `notify_wake` is how the sending loop is told there is something to do.
    pub notify_targets: RwLock<Arc<Vec<Arc<crate::notify::Target>>>>,
    pub notify_wake: Notify,
    /// How each thing FinStats reads from is, for what is said about it (`notify::service_state`).
    pub outages: Mutex<std::collections::HashMap<String, crate::notify::Outage>>,
    /// When a page last said it was showing the downloads, and how to wake their loop.
    pub downloads_watched: Mutex<i64>,
    pub downloads_wake: Notify,
    /// The live channel: what changed, by topic, and who is listening.
    pub live_feed: crate::live::Feed,
    /// The cards drawn as pictures (a published profile, a chapter of the recap's story), those kept and those being
    /// drawn: people's own in one lane and published links' in another, so that a reader without an account, who can
    /// make FinStats draw, cannot keep anybody's own cards waiting.
    pub cards: crate::api::CardLanes,
    /// The theme songs held at once (`api::item_theme`): a place is taken before one is fetched and given back when its reader has it.
    pub theme_permits: Arc<tokio::sync::Semaphore>,
    /// A Tautulli backup is arriving or being unpacked (`api::TautulliArriving`): one at a time, each may be 4 GB.
    pub tautulli_arriving: std::sync::atomic::AtomicBool,
    /// How many calls each key has made to the MCP endpoint in its minute.
    pub mcp_calls: Mutex<crate::mcp::Calls>,
    /// When each kind of work was last started by hand (`api::Minute`): a job, the public-address lookup, a regroup.
    pub ran_by_hand: Mutex<HashMap<&'static str, i64>>,
    /// Wakes background loops when configuration or settings change.
    pub wake: Notify,
    /// A controlled, fail-closed shutdown: when FinStats reads something from Jellyfin it refuses to
    /// act on (a library that came back empty where the database holds thousands of items, the shape
    /// of a Jellyfin that has changed under an upgrade), it declines the destructive change (the data
    /// is kept intact) and asks the process to stop, with a reason, so the operator sees it and can
    /// pin a version or push a fix rather than discovering a wiped install later. `halt` wakes the
    /// serve loop; `halt_reason` is what to print, set once.
    pub halt: Notify,
    pub halt_reason: Mutex<Option<String>>,
}

// No `Debug`: it holds the Jellyfin API key, and nothing should be able to print it by accident.
#[derive(Clone)]
pub struct JfConfig {
    pub url: String,
    pub api_key: String,
    pub server_name: String,
    pub server_version: String,
    /// Set when the connection comes from environment variables rather than the setup wizard.
    pub from_env: bool,
}

// `default`: settings saved by an older version simply lack the newer keys.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Re-read the library when Jellyfin's own scan task finishes instead of on a timer.
    pub follow_jellyfin_scan: bool,
    /// Every Jellyfin user may sign in (they then get `default_permissions`).
    pub allow_user_login: bool,
    /// Permissions every signed-in non-admin has; per-user grants add to these.
    pub default_permissions: Vec<String>,
    /// How often to ask Jellyfin for sessions while somebody is watching…
    pub active_interval_s: i64,
    /// …and while nobody is. A new play is noticed at most this late.
    pub idle_interval_s: i64,
    pub sync_interval_h: i64,
    pub merge_window_s: i64,
    pub min_play_s: i64,
    /// Different people starting the same title within this many seconds are watching together.
    pub group_window_s: i64,
    /// Ask a public "what is my IP" service for this network's address, so that plays from it count as local.
    pub public_ip_lookup: bool,
    /// More addresses that count as home, added by hand.
    pub home_addresses: Vec<String>,
    /// Write a backup this often, in days. 0 turns automatic backups off.
    pub backup_every_d: i64,
    /// How many backups to keep; the oldest go first.
    pub backup_keep: i64,
    /// Fetch DB-IP's free city database and replace it monthly. Off: only a file the owner puts there is used.
    pub geoip_download: bool,
    /// Faster than this between two sightings is impossible travel…
    pub travel_speed_kmh: i64,
    /// …when they are at least this far apart. City databases are often a few hundred km off.
    pub travel_min_km: i64,
    /// Where FinStats answers from outside, so a notification can carry a link back to the page it is
    /// about. FinStats cannot know this by itself; empty means messages carry no link.
    pub public_url: String,
    /// People may publish a profile readable without an account (2.0). Off until an administrator allows it.
    pub public_profiles: bool,
    /// Where people open Jellyfin: its address from outside, which is often not the one FinStats connects
    /// to (a container name, a LAN address). Every "Open in Jellyfin" button points here; empty means the
    /// address FinStats connects to.
    pub jellyfin_public_url: String,
    /// The owner's triggers, one list per job (`schedule`). A job missing here runs on its defaults.
    pub schedules: std::collections::BTreeMap<String, Vec<crate::schedule::Trigger>>,
    /// How far down their list a person's recommendations may reach, 0 (always the top) to 100 (close to an even draw),
    /// for everybody who has not chosen their own (`recommend::pick::temperature`).
    pub recommend_randomness: i64,
    /// What share of a draw of recommendations is a wildcard, in percent, unless a person chose their own.
    pub recommend_wildcard_pct: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { follow_jellyfin_scan: true, allow_user_login: false, default_permissions: vec![], active_interval_s: 1, idle_interval_s: 5, sync_interval_h: 6, merge_window_s: 600, min_play_s: 0, group_window_s: 60, public_ip_lookup: true, home_addresses: vec![], backup_every_d: 7, backup_keep: 5, geoip_download: false, travel_speed_kmh: 900, travel_min_km: 500, public_url: String::new(), public_profiles: false, jellyfin_public_url: String::new(), schedules: Default::default(), recommend_randomness: 35, recommend_wildcard_pct: 10 }
    }
}

impl Settings {
    /// The settings as stored. Ones that cannot be read are an error and never "all defaults": that reset every
    /// switch, grant and schedule without a word, and the next save wrote the defaults over what was there.
    pub fn load(conn: &db::rusqlite::Connection) -> Result<Self> {
        let Some(raw) = db::get_setting(conn, "settings")? else { return Ok(Self::default()) };
        serde_json::from_str(&raw).map_err(|e| {
            anyhow::anyhow!(
                "the settings stored in FinStats' database cannot be read ({e}{}); nothing was changed",
                Self::unreadable(&raw).map(|keys| format!("; the setting{} at fault: {}", if keys.len() == 1 { "" } else { "s" }, keys.join(", "))).unwrap_or_default()
            )
        })
    }

    /// Which keys of a stored blob this version cannot read, each tried on its own; `None` when that cannot be told.
    fn unreadable(raw: &str) -> Option<Vec<String>> {
        let serde_json::Value::Object(all) = serde_json::from_str(raw).ok()? else { return None };
        let bad: Vec<String> =
            all.into_iter().filter(|(k, v)| serde_json::from_value::<Self>(serde_json::json!({ k.as_str(): v })).is_err()).map(|(k, _)| k).collect();
        (!bad.is_empty()).then_some(bad)
    }

    pub fn validate(&self) -> Result<(), String> {
        let check = |name: &str, v: i64, lo: i64, hi: i64| {
            if (lo..=hi).contains(&v) { Ok(()) } else { Err(i18n::t("server.state.between", &[("name", name.into()), ("lo", lo.into()), ("hi", hi.into())])) }
        };
        if let Some(bad) = self.default_permissions.iter().find(|p| !crate::auth::GRANTABLE.contains(&p.as_str())) {
            return Err(i18n::t("server.state.unknown_permission", &[("name", bad.into())]));
        }
        if let Some(bad) = self.home_addresses.iter().find(|a| crate::network::canonical(a).is_none()) {
            return Err(i18n::t("server.state.not_an_ip", &[("address", bad.into())]));
        }
        if self.home_addresses.len() > 50 {
            return Err(i18n::t("server.state.too_many_homes", &[("max", 50.into())]));
        }
        if !self.public_url.is_empty() {
            let url = self.public_url.trim();
            if !(url.starts_with("http://") || url.starts_with("https://")) || reqwest::Url::parse(url).is_err() {
                return Err(i18n::t("server.state.public_url", &[]));
            }
            if url.len() > 300 {
                return Err(i18n::t("server.state.address_too_long", &[]));
            }
        }
        if !self.jellyfin_public_url.is_empty() {
            let url = self.jellyfin_public_url.trim();
            let parsed = reqwest::Url::parse(url).ok().filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty()));
            if parsed.is_none() || url.len() > 300 {
                return Err(i18n::t("server.state.jellyfin_public_url", &[]));
            }
        }
        for (task, triggers) in &self.schedules {
            crate::schedule::validate(task, triggers)?;
        }
        check("backup_every_d", self.backup_every_d, 0, 365)?;
        check("backup_keep", self.backup_keep, 1, 100)?;
        check("travel_speed_kmh", self.travel_speed_kmh, 100, 5_000)?;
        check("travel_min_km", self.travel_min_km, 50, 5_000)?;
        check("active_interval_s", self.active_interval_s, 1, 60)?;
        check("idle_interval_s", self.idle_interval_s, 1, 60)?;
        check("sync_interval_h", self.sync_interval_h, 1, 168)?;
        check("merge_window_s", self.merge_window_s, 0, 3_600)?;
        check("group_window_s", self.group_window_s, 5, 600)?;
        check("min_play_s", self.min_play_s, 0, 3_600)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct CollectorStatus {
    pub connected: bool,
    /// When the collector last had a fresh picture, whichever transport brought it.
    pub last_poll_at: i64,
    pub active_sessions: usize,
    pub error: Option<String>,
    /// `socket` while Jellyfin is pushing, `poll` while FinStats is asking.
    pub transport: &'static str,
    /// Why the socket is not the transport right now; `None` while it is.
    pub socket_error: Option<crate::socket::Why>,
    /// The socket is open and carrying, whichever transport brought the last list. While something
    /// plays that list comes from a poll, and the socket is still the thing that will say it stopped.
    pub socket_live: bool,
    /// What the collector is doing in one word (`idle_socket`, `playing_poll`, `paused_socket` or
    /// `fallback`) and whether Jellyfin is currently subscribed to for session pushes.
    pub session_mode: &'static str,
    /// What is true on the wire: a connection that is open, and a subscription actually sent on it.
    pub socket_connected: bool,
    pub socket_subscribed: bool,
    /// The beat actually being asked at, in seconds; `None` while nothing is being asked for.
    pub poll_interval_s: Option<i64>,
    /// When `session_mode` last changed.
    pub mode_since: i64,
}

/// Before the first sighting FinStats is asking, like every version before this one.
impl Default for CollectorStatus {
    fn default() -> Self {
        Self { connected: false, last_poll_at: 0, active_sessions: 0, error: None, transport: "poll", socket_error: None, socket_live: false, session_mode: "fallback", socket_connected: false, socket_subscribed: false, poll_interval_s: None, mode_since: 0 }
    }
}

impl AppState {
    /// FinStats as it starts: what it was told and what it read from its database, and everything else empty. The one
    /// place the state is put together, for the server and for the tests' app alike.
    pub fn new(db: Db, data_dir: PathBuf, device_id: String, trust_proxy: crate::auth::Proxies, config: Option<JfConfig>, settings: Settings, setup_code: Option<String>) -> AppState {
        AppState {
            db,
            data_dir,
            http: crate::jellyfin::http_client(),
            device_id,
            trust_proxy,
            config: RwLock::new(config),
            settings: RwLock::new(settings),
            settings_write: Default::default(),
            tasks: Tasks::new(),
            live: RwLock::new(vec![]),
            collector: RwLock::new(CollectorStatus::default()),
            sign_ins: Default::default(),
            quick_connect: Default::default(),
            setup_code,
            geo: Default::default(),
            services: Default::default(),
            service_health: Default::default(),
            services_http: crate::services::Http::new(),
            downloads: Default::default(),
            wishes: Default::default(),
            downloads_watched: Mutex::new(0),
            downloads_wake: Notify::new(),
            live_feed: Default::default(),
            cards: Default::default(),
            theme_permits: Arc::new(tokio::sync::Semaphore::new(crate::api::THEMES_AT_ONCE)),
            tautulli_arriving: Default::default(),
            mcp_calls: Default::default(),
            ran_by_hand: Default::default(),
            jf_jobs: Mutex::new(Default::default()),
            notify_targets: Default::default(),
            notify_wake: Notify::new(),
            outages: Default::default(),
            wake: Notify::new(),
            halt: Notify::new(),
            halt_reason: Mutex::new(None),
        }
    }

    pub fn jellyfin(&self) -> Option<Jellyfin> {
        let cfg = self.config.read().unwrap();
        cfg.as_ref().map(|c| Jellyfin::new(self.http.clone(), &c.url, Some(c.api_key.clone()), &self.device_id))
    }

    /// For a sign-in, as a device of its own: Jellyfin ends every session of a device when one of its tokens is signed out,
    /// which every sign-in's is at once, and under FinStats' own id that cut the connection plays are recorded over.
    pub fn jellyfin_anonymous(&self, url: &str) -> Jellyfin {
        Jellyfin::new(self.http.clone(), url, None, &format!("{}-sign-in", self.device_id))
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    /// The one way to change the settings: read what is current, change it, check it, store it and let everyone see it,
    /// one change at a time. Each writes the whole blob, so two at once (the settings page and a task's schedule, say)
    /// lost whichever was stored first. (before, after); a change that is refused or fails changes nothing.
    #[cfg_attr(not(test), allow(dead_code))] // every change the server makes brings something with it (`update_settings_then`)
    pub async fn update_settings(self: &Arc<Self>, change: impl FnOnce(&mut Settings) -> Result<(), ApiError>) -> Result<(Settings, Settings), ApiError> {
        self.update_settings_then(change, |_, before, next| async move { Ok((before, next)) }).await
    }

    /// `update_settings`, and `then` after it with (before, after): what the change brings with it (a regroup, the line in
    /// the audit log). Storing, publishing and `then` run in a task of their own, which whoever asked cannot stop half
    /// way: hyper drops a handler whose connection closed, and the write it had begun landed all the same, so the
    /// database held the new settings and everything running the old ones. `then` runs once the next change may begin.
    pub async fn update_settings_then<T, F>(
        self: &Arc<Self>,
        change: impl FnOnce(&mut Settings) -> Result<(), ApiError>,
        then: impl FnOnce(App, Settings, Settings) -> F + Send + 'static,
    ) -> Result<T, ApiError>
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, ApiError>> + Send + 'static,
    {
        let one_at_a_time = self.settings_write.clone().lock_owned().await;
        let before = self.settings();
        let mut next = before.clone();
        change(&mut next)?;
        next.validate().map_err(ApiError::bad_request)?;
        let raw = serde_json::to_string(&next).map_err(anyhow::Error::from)?;
        let app = self.clone();
        let whole = tokio::spawn(i18n::carry(async move {
            app.db.call(move |c| db::set_setting(c, "settings", &raw)).await?;
            *app.settings.write().unwrap() = next.clone();
            // Default permissions and who may sign in live here: an open live connection re-reads what it may see.
            app.live_feed.recheck();
            drop(one_at_a_time);
            then(app, before, next).await
        }));
        whole.await.map_err(anyhow::Error::from)?
    }

    /// Refuse to go on: keep whatever is already stored, record why, and ask the serve loop to shut
    /// down cleanly. Only the first reason is kept: the first thing to notice a broken read is the
    /// one that matters, and a flood of follow-on errors must not bury it. Safe to call from anywhere,
    /// including inside a `db.call` closure.
    pub fn request_halt(&self, reason: impl Into<String>) {
        let reason = reason.into();
        let mut slot = self.halt_reason.lock().unwrap();
        if slot.is_none() {
            tracing::error!("halting: {reason}");
            *slot = Some(reason);
            // `notify_one` keeps a permit when nobody is waiting yet (the serve loop may not have started).
            self.halt.notify_one();
        }
    }

    pub fn halt_reason(&self) -> Option<String> {
        self.halt_reason.lock().unwrap().clone()
    }

    pub fn is_configured(&self) -> bool {
        self.config.read().unwrap().is_some()
    }
}

// ---------------------------------------------------------------- tasks

#[derive(Clone, Debug, Serialize)]
pub struct TaskState {
    pub id: &'static str,
    pub state: &'static str,
    pub message: Option<String>,
    pub progress: Option<f64>,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub error: Option<String>,
    pub result: Option<Value>,
}

#[derive(Clone)]
pub struct Tasks(Arc<Mutex<BTreeMap<&'static str, TaskState>>>);

pub const TASK_IDS: [&str; 16] = ["sync_users", "sync_libraries", "sync_events", "sync_server", "sync_userdata", "sync_changes", "import", "import_streamystats", "import_tautulli", "backup", "restore", "geoip", "sync_upcoming", "sync_requests", "sync_grabs", "people_images"];

impl Tasks {
    pub fn new() -> Self {
        let map = TASK_IDS
            .iter()
            .map(|id| {
                (*id, TaskState { id, state: "idle", message: None, progress: None, started_at: None, finished_at: None, error: None, result: None })
            })
            .collect();
        Tasks(Arc::new(Mutex::new(map)))
    }

    /// Like `start`, and nothing as well while any of `exclusive` is running: the check and the claim are
    /// one step under one lock, so two uploads posted together cannot both pass the check.
    pub fn start_alone(&self, id: &'static str, message: &str, exclusive: &[&str]) -> Option<TaskRun> {
        let map = self.0.lock().unwrap();
        if exclusive.iter().any(|other| map.get(other).is_some_and(|t| t.state == "running")) {
            return None;
        }
        Self::start_in(map, id, message).then(|| TaskRun { tasks: self.clone(), id, live: true })
    }

    /// Starts the job, and answers the run whoever does its work holds until it has said how it went (`TaskRun`).
    /// Nothing when the job is already running.
    pub fn start(&self, id: &'static str, message: &str) -> Option<TaskRun> {
        Self::start_in(self.0.lock().unwrap(), id, message).then(|| TaskRun { tasks: self.clone(), id, live: true })
    }

    fn start_in(mut map: std::sync::MutexGuard<'_, BTreeMap<&'static str, TaskState>>, id: &'static str, message: &str) -> bool {
        let t = map.get_mut(id).expect("unknown task");
        if t.state == "running" {
            return false;
        }
        *t = TaskState {
            id,
            state: "running",
            message: Some(message.to_string()),
            progress: None,
            started_at: Some(db::now()),
            finished_at: None,
            error: None,
            result: None,
        };
        true
    }

    pub fn update(&self, id: &'static str, message: impl Into<String>, progress: Option<f64>) {
        if let Some(t) = self.0.lock().unwrap().get_mut(id) {
            t.message = Some(message.into());
            t.progress = progress.map(|p| p.clamp(0.0, 1.0));
        }
    }

    fn finish(&self, id: &'static str, outcome: Result<(String, Option<Value>)>) {
        if let Some(t) = self.0.lock().unwrap().get_mut(id) {
            t.finished_at = Some(db::now());
            t.progress = None;
            match outcome {
                Ok((msg, result)) => {
                    t.state = "ok";
                    t.message = Some(msg);
                    t.result = result;
                }
                Err(e) => {
                    tracing::error!("task {id} failed: {e:#}");
                    t.state = "error";
                    t.error = Some(format!("{e:#}"));
                    t.message = Some(i18n::t("server.state.failed", &[]));
                }
            }
        }
    }

    /// The last finished runs from before a restart, for jobs that have not run since.
    pub fn remember(&self, runs: Vec<crate::schedule::LastRun>) {
        let mut map = self.0.lock().unwrap();
        for run in runs {
            let Some(t) = map.values_mut().find(|t| t.id == run.task) else { continue };
            if t.state != "idle" {
                continue;
            }
            t.state = if run.ok { "ok" } else { "error" };
            (t.started_at, t.finished_at, t.message, t.error) = (run.started_at, run.finished_at, run.message, run.error);
        }
    }

    pub fn snapshot(&self) -> Vec<TaskState> {
        self.0.lock().unwrap().values().cloned().collect()
    }
}

/// A job that was started, held by whoever does its work until the work has said how it went (`finish`). A job that
/// was started is always finished: every runner had to remember that on every path, and one that panicked or returned
/// after its work (in the notice of a failure, in what it starts next) left the job "running" for good, which no
/// trigger starts again. The run is the only way to finish a job, and one let go of unfinished ends it as a failure
/// itself, in the words of a run that a bug stopped (`schedule::caught`'s): that is what lets go of one.
pub struct TaskRun {
    tasks: Tasks,
    id: &'static str,
    live: bool,
}

impl TaskRun {
    /// How the work went: what the job says, and what it made.
    pub fn finish(mut self, outcome: Result<(String, Option<Value>)>) {
        self.live = false;
        self.tasks.finish(self.id, outcome);
    }
}

impl Drop for TaskRun {
    fn drop(&mut self) {
        if self.live {
            let why = i18n::t("server.schedule.no_message", &[]);
            self.tasks.finish(self.id, Err(anyhow::anyhow!(i18n::t("server.schedule.panicked", &[("why", why.into())]))));
        }
    }
}

/// The next connection to `listener` that FinStats made, within `within`, with the head of its request; `None` when none
/// came. A test asking "did FinStats knock here?" must not count strangers: an editor on the same machine sends a `GET /`
/// to every port that opens on localhost, and that made such tests fail at random.
#[cfg(test)]
pub async fn finstats_knock(listener: &tokio::net::TcpListener, within: std::time::Duration) -> Option<(tokio::net::TcpStream, String)> {
    use tokio::io::AsyncReadExt;
    tokio::time::timeout(within, async {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { continue };
            let mut buf = vec![0u8; 8192];
            let n = tokio::time::timeout(std::time::Duration::from_secs(1), sock.read(&mut buf)).await.ok().and_then(Result::ok).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).into_owned();
            if head.to_ascii_lowercase().contains("\r\nuser-agent: finstats") {
                return (sock, head);
            }
        }
    })
    .await
    .ok()
}

/// An app with an empty database and no connections, for tests that need one.
#[cfg(test)]
pub fn test_app() -> App {
    Arc::new(AppState::new(db::Db::open_in_memory().expect("in-memory database"), std::env::temp_dir(), "test".into(), Default::default(), None, Settings::default(), None))
}

// ---------------------------------------------------------------- errors

#[derive(Debug)]
pub struct ApiError(pub StatusCode, pub String);

impl ApiError {
    pub fn new(status: StatusCode, msg: impl Into<String>) -> Self {
        ApiError(status, msg.into())
    }
    pub fn bad_request(msg: impl Into<String>) -> Self {
        ApiError(StatusCode::BAD_REQUEST, msg.into())
    }
    /// "Play not found", in the page's language: `what` names the thing in English, and its sentence is
    /// `server.not_found.<what as a key>` (`Film or show` → `film_or_show`).
    pub fn not_found(what: &str) -> Self {
        ApiError(StatusCode::NOT_FOUND, said("server.not_found", what, "server.errors.not_found"))
    }
    pub fn forbidden() -> Self {
        ApiError(StatusCode::FORBIDDEN, i18n::t("server.errors.admins_only", &[]))
    }
    /// "You don't have permission to see the server…": `what` in English, its sentence `server.not_permitted.<key>`.
    pub fn not_permitted(what: &str) -> Self {
        ApiError(StatusCode::FORBIDDEN, said("server.not_permitted", what, "server.errors.not_permitted"))
    }
}

/// The sentence about `what` under `branch`, or the general one with `what` in it for a thing that has none.
fn said(branch: &str, what: &str, general: &str) -> String {
    let key = format!("{branch}.{}", what.to_ascii_lowercase().replace(|c: char| !c.is_ascii_alphanumeric(), "_"));
    let s = i18n::t(&key, &[]);
    if s == key { i18n::t(general, &[("what", what.into())]) } else { s }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        tracing::error!("request failed: {e:#}");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, i18n::t("server.errors.internal", &[]))
    }
}

impl From<db::rusqlite::Error> for ApiError {
    fn from(e: db::rusqlite::Error) -> Self {
        anyhow::Error::from(e).into()
    }
}

pub type ApiResult<T = Json<Value>> = Result<T, ApiError>;

/// A form refused, and which of its fields the refusal is about: a page puts the words under that field by its name,
/// never by finding a field's name in the words, which are in the reader's language.
#[derive(Debug)]
pub struct FormError {
    pub error: ApiError,
    pub field: Option<&'static str>,
}

impl FormError {
    /// A 400 about `field`, the key the request carried it under (`url`, `topic`, `secret`, `from`, …).
    pub fn at(field: &'static str, message: impl Into<String>) -> FormError {
        FormError { error: ApiError::bad_request(message), field: Some(field) }
    }
}

impl From<ApiError> for FormError {
    fn from(error: ApiError) -> FormError {
        FormError { error, field: None }
    }
}

impl From<anyhow::Error> for FormError {
    fn from(e: anyhow::Error) -> FormError {
        ApiError::from(e).into()
    }
}

impl IntoResponse for FormError {
    fn into_response(self) -> Response {
        match self.field {
            None => self.error.into_response(),
            Some(field) => (self.error.0, Json(json!({ "error": self.error.1, "field": field }))).into_response(),
        }
    }
}

/// What a handler with a form answers: an `ApiResult` whose refusal may name its field.
pub type FormResult = Result<Json<Value>, FormError>;

#[cfg(test)]
mod tests {
    use super::*;

    /// A stranger's request on the port is not FinStats knocking; FinStats' own, after it, is.
    #[tokio::test]
    async fn a_knock_counts_only_when_finstats_made_it() {
        use tokio::io::AsyncWriteExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut stranger = tokio::net::TcpStream::connect(addr).await.unwrap();
        stranger.write_all(b"GET / HTTP/1.1\r\nhost: localhost\r\nuser-agent: node\r\n\r\n").await.unwrap();
        assert!(finstats_knock(&listener, std::time::Duration::from_millis(200)).await.is_none(), "a stranger counted");
        // Long enough for a machine busy with the rest of the suite: the knock is returned as soon as it comes.
        let sent = tokio::spawn(async move { crate::jellyfin::http_client().get(format!("http://{addr}/System/Info")).timeout(std::time::Duration::from_secs(5)).send().await });
        let (_, head) = finstats_knock(&listener, std::time::Duration::from_secs(5)).await.expect("FinStats' own request");
        assert!(head.starts_with("GET /System/Info "), "{head}");
        drop(sent);
    }

    /// A form's refusal says which field it is about beside the words, and any other refusal is the API's own.
    #[tokio::test]
    async fn a_forms_refusal_names_its_field_beside_the_words() {
        let answer = |e: FormError| async {
            let resp = e.into_response();
            (resp.status(), serde_json::from_slice::<Value>(&axum::body::to_bytes(resp.into_body(), 4096).await.unwrap()).unwrap())
        };
        assert_eq!(answer(FormError::at("topic", "Enter the topic")).await, (StatusCode::BAD_REQUEST, json!({ "error": "Enter the topic", "field": "topic" })));
        assert_eq!(answer(ApiError::bad_request("At most 20 destinations").into()).await, (StatusCode::BAD_REQUEST, json!({ "error": "At most 20 destinations" })));
        assert_eq!(answer(ApiError::forbidden().into()).await.0, StatusCode::FORBIDDEN);
    }

    /// Settings that cannot be read are an error, never "all defaults": read as defaults, every switch, grant and
    /// schedule went back to its default without a word, and the next save wrote the defaults over what was there.
    #[test]
    fn settings_that_cannot_be_read_are_refused_not_reset() {
        let db = db::Db::open_in_memory().unwrap();
        let c = db.conn().unwrap();
        db::set_setting(&c, "settings", r#"{"min_play_s": 42, "active_interval_s": "fast"}"#).unwrap();
        let err = Settings::load(&c).expect_err("unreadable settings must not load as defaults");
        assert!(format!("{err:#}").contains("active_interval_s"), "says which setting: {err:#}");
        db::set_setting(&c, "settings", r#"{"min_play_s": 42}"#).unwrap();
        assert_eq!(Settings::load(&c).unwrap().min_play_s, 42, "a key that is missing is still its default");
    }

    /// Two changes to the settings at once (the settings page and a task's schedule, say) each wrote the whole
    /// blob as it had read it, and whichever wrote last took the other's change with it.
    #[tokio::test]
    async fn changes_to_the_settings_made_at_once_all_land() {
        let app = test_app();
        let changes: Vec<_> = (1..=10)
            .map(|i| {
                let app = app.clone();
                tokio::spawn(async move { app.update_settings(move |s| {
                    s.home_addresses.push(format!("192.168.1.{i}"));
                    Ok(())
                }).await.map(|_| ()).map_err(|e| e.1) })
            })
            .collect();
        for change in changes {
            change.await.unwrap().unwrap();
        }
        assert_eq!(app.settings().home_addresses.len(), 10, "in memory");
        let stored = app.db.call(|c| Settings::load(c)).await.unwrap();
        assert_eq!(stored.home_addresses.len(), 10, "in the database");
    }

    /// hyper drops a handler whose connection closed, and the write it had begun lands all the same: the database then
    /// held the new settings and everything running the old ones, until a restart, or until the next save (made from
    /// the ones in memory) wrote them over. A change is stored and published where its caller cannot stop it half way.
    #[tokio::test]
    async fn a_settings_change_whose_caller_went_away_is_still_published() {
        let app = test_app();
        // Begun, and dropped at the first thing it waits for.
        let gone = futures_util::FutureExt::now_or_never(app.update_settings(|s| {
            s.min_play_s = 42;
            Ok(())
        }));
        assert!(gone.is_none(), "the change was made before its caller could leave");
        let began = std::time::Instant::now();
        while app.db.call(|c| Settings::load(c)).await.unwrap().min_play_s != 42 {
            assert!(began.elapsed() < std::time::Duration::from_secs(30), "the write never landed");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        // Whoever is changing the settings holds this until the change is published.
        drop(app.settings_write.lock().await);
        assert_eq!(app.settings().min_play_s, 42, "stored, and everything running still goes by the old settings");
    }

    #[tokio::test]
    async fn a_change_that_breaks_a_rule_changes_nothing() {
        let app = test_app();
        let refused = app.update_settings(|s| {
            s.min_play_s = -1;
            Ok(())
        })
        .await;
        assert!(refused.is_err());
        assert_eq!(app.settings().min_play_s, Settings::default().min_play_s);
        assert_eq!(app.db.call(|c| db::get_setting(c, "settings")).await.unwrap(), None, "nothing stored");
    }

    /// `PUT /api/settings` takes any key of the blob, `schedules` included, so the rule for a schedule holds there too.
    #[test]
    fn a_schedule_is_checked_wherever_it_is_saved() {
        use crate::schedule::{Trigger, When};
        let with = |task: &str, list: Vec<Trigger>| Settings { schedules: [(task.to_string(), list)].into(), ..Settings::default() }.validate();
        assert!(with("backup", vec![Trigger::new(When::Daily { at_min: 180 })]).is_ok());
        assert!(with("backup", vec![]).is_ok(), "no triggers: by hand only");
        assert!(with("import", vec![Trigger::new(When::Startup)]).is_err());
        assert!(with("backup", vec![Trigger::new(When::Interval { every_s: 1 })]).is_err());
    }

    #[test]
    fn a_restart_is_merged_within_an_hour_at_most() {
        // Plays the same person restarts on the same device within the window become one row, and imports skip what
        // falls within it of another tracker's: a day merged every rewatch for good. The gaps measured are under ten minutes.
        let with = |s: i64| Settings { merge_window_s: s, ..Settings::default() }.validate();
        assert!(with(3600).is_ok());
        assert!(with(3601).is_err());
    }

    /// Jellyfin ends every session of a device when one of its tokens is signed out, and a sign-in signs its own out at
    /// once: under FinStats' own id, each sign-in cut the connection plays are recorded over.
    #[test]
    fn a_sign_in_is_another_device_than_the_one_listening() {
        let app = test_app();
        let device = |j: crate::jellyfin::Jellyfin| j.socket_handshake().unwrap().1.split("DeviceId=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        let listening = device(Jellyfin::new(app.http.clone(), "http://box:8096", Some("k".into()), &app.device_id));
        let signing_in = device(app.jellyfin_anonymous("http://box:8096"));
        assert_ne!(signing_in, listening);
        assert!(signing_in.starts_with(&listening), "and is told from another FinStats': {signing_in}");
    }

    #[test]
    fn jellyfins_address_for_people_is_an_http_address_or_nothing() {
        let with = |url: &str| Settings { jellyfin_public_url: url.into(), ..Settings::default() }.validate();
        assert!(with("").is_ok(), "empty: the address FinStats connects to");
        assert!(with("https://jellyfin.example.com").is_ok());
        assert!(with("http://192.168.1.10:8096/jf").is_ok());
        for bad in ["jellyfin.example.com", "ftp://jellyfin.example.com", "javascript:alert(1)", "https://"] {
            assert!(with(bad).is_err(), "{bad} was accepted");
        }
    }

    /// An import and a restore each hold the database in one long transaction: two at once, and the second
    /// fails after minutes with "database is locked". Checking the others and claiming the slot is one step.
    #[test]
    fn only_one_writer_of_history_at_a_time() {
        let t = Tasks::new();
        let writers = ["import", "import_streamystats", "restore"];
        let import = t.start_alone("import", "Receiving backup", &writers).expect("nothing else is writing");
        assert!(t.start_alone("restore", "Reading backup", &writers).is_none(), "a restore alongside an import");
        assert!(t.start_alone("import_streamystats", "Receiving backup", &writers).is_none());
        assert!(t.start_alone("import", "Receiving backup", &writers).is_none(), "the same one twice");
        import.finish(Ok(("done".into(), None)));
        assert!(t.start_alone("restore", "Reading backup", &writers).is_some());
    }

    /// A job that was started is always finished, and the run itself sees to it: each runner had to remember to on
    /// every path, and one dropped before it did (its task cancelled, a return before the end) left the job "running"
    /// for good, which no trigger starts again.
    #[test]
    fn a_job_whose_runner_is_dropped_is_not_left_running() {
        let t = Tasks::new();
        let state = |id: &str| t.snapshot().into_iter().find(|task| task.id == id).unwrap();
        let run = t.start("sync_users", "Starting").expect("it is not running");
        assert!(t.start("sync_users", "Starting").is_none(), "started twice");
        drop(run);
        let left = state("sync_users");
        assert_eq!(left.state, "error");
        assert!(left.error.is_some_and(|e| e.contains("stopped this run")), "it does not say why it ended");
        assert!(left.finished_at.is_some());
        // A run that said how it went is not marked interrupted after it.
        t.start("sync_users", "Starting").expect("a dropped run kept the job").finish(Ok(("12 users".into(), None)));
        assert_eq!((state("sync_users").state, state("sync_users").message.as_deref()), ("ok", Some("12 users")));
    }

    /// What a runner does once the work has answered (the notice of a failure, the job it starts next) can panic like
    /// anything else, and the job was finished only after it.
    #[tokio::test]
    async fn a_job_whose_follow_up_panics_is_still_finished() {
        let t = Tasks::new();
        let run = t.start("geoip", "Starting").unwrap();
        let runner = tokio::spawn(async move {
            let _work = async { Ok::<_, anyhow::Error>("downloaded") }.await;
            if true {
                panic!("the places could not be read again");
            }
            run.finish(Ok(("downloaded".into(), None)));
        });
        assert!(runner.await.expect_err("the follow-up did not panic").is_panic());
        let left = t.snapshot().into_iter().find(|task| task.id == "geoip").unwrap();
        assert_eq!(left.state, "error", "the job is running for good");
        assert!(t.start("geoip", "Starting").is_some(), "and can never be started again");
    }

    /// The scheduler is spawned before the server starts waiting on `halt`: a halt asked for in between
    /// must still stop it, not be lost with the process running on.
    #[tokio::test]
    async fn a_halt_asked_for_before_anyone_waits_still_stops_the_server() {
        let app = test_app();
        app.request_halt("the library read came back empty");
        let woke = tokio::time::timeout(std::time::Duration::from_millis(200), app.halt.notified()).await;
        assert!(woke.is_ok(), "the halt was lost");
    }
}
