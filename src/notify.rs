//! What FinStats has to say, and where it says it.
//!
//! Everything FinStats works out is otherwise only visible on a page somebody has to remember to open.
//! This is the one way out: an *event* is raised where the thing is noticed, and every *destination*
//! that asked for that kind of event is sent a message about it.
//!
//! This is also the first thing FinStats ever sends anywhere, so the rules are narrow and every one of
//! them is a test rather than a habit:
//!
//! - **Nothing leaves unless it was asked for.** A destination is a row somebody entered, with the kinds
//!   of event it wants ticked. No destination, no request; an unticked kind, no request.
//! - **Addresses and places stay behind a switch.** An event carries two bags: `data`, which any
//!   destination may be told, and `private` (IP addresses, coordinates), which is only rendered for a
//!   destination whose owner switched "include addresses" on. `message()` is the only thing that can
//!   reach either, so the rule holds by construction.
//! - **An event is written once.** `raise` is `INSERT OR IGNORE` on `dedupe`, exactly like
//!   `security_alerts`, so deriving the same thing twice sends nothing twice. Delivery is a separate row
//!   per destination with its own attempts and clock: a webhook that is down delays nothing else.
//! - **Nothing old is ever sent.** Something found more than `HISTORIC_S` after it happened is recorded
//!   and marked `historic`, and a destination never hears about anything that happened before it existed.
//!   Between them, adding a destination cannot flood it with a year of history.
//! - **A personal destination carries exactly what its owner can see in the app** (`Need`, checked against
//!   the same `Perms` every page is checked against), and may only point at a public host: it is somebody
//!   else's address that FinStats would be making requests to.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::auth::{AuthUser, Perms};
use crate::channels::{self, Channel};
use crate::db::rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use crate::db;
use crate::i18n::t;
use crate::state::{ApiError, ApiResult, App, Settings};

/// Found this long after it happened, an event is history: it is recorded, and nobody is told.
pub const HISTORIC_S: i64 = 6 * 3_600;
/// At most this many destinations in total, and this many belonging to one person.
const MAX_TARGETS: usize = 20;
const MAX_OWN_TARGETS: usize = 5;
/// A destination is sent at most this many messages a minute; the rest wait for the next one.
const PER_MINUTE: usize = 20;
/// How long the history of what was sent is kept. Long enough to answer "did I hear about that?", and
/// short enough that a server where every play is announced does not keep a row for each one for ever.
/// Nothing depends on an old row: every source either re-derives only the last few hours or raises an
/// event once, when the thing itself is first written down.
const KEEP_S: i64 = 30 * 86_400;

// ---------------------------------------------------------------- the catalogue

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Security,
    Housekeeping,
    Library,
    Playback,
}

impl Group {
    pub const ALL: [Group; 4] = [Group::Security, Group::Housekeeping, Group::Library, Group::Playback];

    pub fn key(self) -> &'static str {
        match self {
            Group::Security => "security",
            Group::Housekeeping => "housekeeping",
            Group::Library => "library",
            Group::Playback => "playback",
        }
    }

    pub fn label(self) -> String {
        t(&format!("server.notify.group.{}", self.key()), &[])
    }
}

/// Who may be told about an event of this kind on a destination of their own. A destination belonging to
/// the server itself is not filtered: only a Jellyfin administrator can add one, and they see everything.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Nobody in particular is in it.
    Anyone,
    /// About a person: their own always, somebody else's needs `see_everyone`.
    Person,
    /// About a person *and* where they were: `see_network` as well, which is `security::gate`'s rule.
    Place,
    /// Attempts on somebody's account: `see_server` on top of `Place`, as on the Security page.
    SignIns,
    /// About the server's jobs and connections: `see_server` and `manage`, as the pages that show their failures. A
    /// failure names a person (whose played flags were refused) or a service's internal address.
    Server,
    /// Somebody's own and nobody else's, such as their watchlist (2.1): their own destinations only, whatever anybody else
    /// may see, and never a destination of the server's.
    Owner,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Travel,
    NewCountry,
    FailedSignIns,
    TaskFailed,
    BackupFailed,
    ServiceDown,
    ServiceBack,
    NewItems,
    RequestAvailable,
    PlayStarted,
    PlayStopped,
    /// In December: a person's year in review is ready (2.0).
    RecapReady,
    /// A title somebody was waiting for on their watchlist is in the library (2.1).
    WatchlistAvailable,
    /// The message the Test button sends. Never ticked, never fanned out: it goes to one destination.
    Test,
}

impl Kind {
    pub const ALL: [Kind; 14] = [
        Kind::Travel, Kind::NewCountry, Kind::FailedSignIns, Kind::TaskFailed, Kind::BackupFailed, Kind::ServiceDown,
        Kind::ServiceBack, Kind::NewItems, Kind::RequestAvailable, Kind::PlayStarted, Kind::PlayStopped, Kind::RecapReady,
        Kind::WatchlistAvailable, Kind::Test,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Kind::Travel => "travel",
            Kind::NewCountry => "new_country",
            Kind::FailedSignIns => "failed_sign_ins",
            Kind::TaskFailed => "task_failed",
            Kind::BackupFailed => "backup_failed",
            Kind::ServiceDown => "service_down",
            Kind::ServiceBack => "service_back",
            Kind::NewItems => "new_items",
            Kind::RequestAvailable => "request_available",
            Kind::PlayStarted => "play_started",
            Kind::PlayStopped => "play_stopped",
            Kind::RecapReady => "recap_ready",
            Kind::WatchlistAvailable => "watchlist_available",
            Kind::Test => "test",
        }
    }

    pub fn from_key(key: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.key() == key)
    }

    /// Its name on a page, in the reader's language.
    pub fn label(self) -> String {
        t(&format!("server.notify.kind.{}.label", self.key()), &[])
    }

    /// One line, in the owner's words, for the list of things a destination can be told about.
    pub fn what(self) -> String {
        t(&format!("server.notify.kind.{}.what", self.key()), &[])
    }

    pub fn group(self) -> Option<Group> {
        Some(match self {
            Kind::Travel | Kind::NewCountry | Kind::FailedSignIns => Group::Security,
            Kind::TaskFailed | Kind::BackupFailed | Kind::ServiceDown | Kind::ServiceBack => Group::Housekeeping,
            Kind::NewItems | Kind::RequestAvailable | Kind::RecapReady | Kind::WatchlistAvailable => Group::Library,
            Kind::PlayStarted | Kind::PlayStopped => Group::Playback,
            Kind::Test => return None,
        })
    }

    pub fn severity(self) -> &'static str {
        match self {
            Kind::Travel => ALERT,
            Kind::FailedSignIns | Kind::TaskFailed | Kind::BackupFailed | Kind::ServiceDown => WARN,
            _ => INFO,
        }
    }

    pub fn need(self) -> Need {
        match self {
            Kind::Travel | Kind::NewCountry => Need::Place,
            Kind::FailedSignIns => Need::SignIns,
            Kind::TaskFailed | Kind::BackupFailed | Kind::ServiceDown | Kind::ServiceBack => Need::Server,
            Kind::RequestAvailable | Kind::PlayStarted | Kind::PlayStopped | Kind::RecapReady => Need::Person,
            Kind::NewItems | Kind::Test => Need::Anyone,
            Kind::WatchlistAvailable => Need::Owner,
        }
    }

    /// Everything a destination can ask for. The test message is not on the list: it is sent by hand.
    pub fn tickable() -> impl Iterator<Item = Kind> {
        Kind::ALL.into_iter().filter(|k| k.group().is_some())
    }

    /// What a new destination starts with ticked. The chatty one is left off on purpose, and so is what is only
    /// ever somebody's own: its owner ticks it on a destination of theirs.
    pub fn default_events() -> Vec<String> {
        Kind::tickable().filter(|k| k.group() != Some(Group::Playback) && k.need() != Need::Owner).map(|k| k.key().to_string()).collect()
    }
}

pub const INFO: &str = "info";
pub const WARN: &str = "warn";
pub const ALERT: &str = "alert";
pub const SEVERITIES: [&str; 3] = [INFO, WARN, ALERT];

fn rank(severity: &str) -> usize {
    SEVERITIES.iter().position(|s| *s == severity).unwrap_or(0)
}

/// `rank` for SQL, turned round: what sorts the most severe of `column` first. The order is `SEVERITIES`' and written
/// there alone; one this version does not know is the least, as in `rank`.
fn severest_first(column: &str) -> String {
    let least = SEVERITIES.len() - 1;
    let known: String = SEVERITIES.iter().enumerate().skip(1).map(|(rank, severity)| format!(" WHEN '{severity}' THEN {}", least - rank)).collect();
    format!("CASE {column}{known} ELSE {least} END")
}

// ---------------------------------------------------------------- an event

/// Something worth telling somebody about. `data` is what any destination may be told; `private` holds
/// the addresses and coordinates that only a destination with "include addresses" ever sees.
pub struct Event {
    pub kind: Kind,
    pub at: i64,
    pub dedupe: String,
    pub severity: &'static str,
    pub user_id: Option<String>,
    pub user_name: Option<String>,
    pub title: String,
    pub body: String,
    /// A path inside FinStats (`/security`), joined with `public_url` when a message is built.
    pub link: Option<String>,
    data: Vec<(String, String)>,
    private: Vec<(String, String)>,
}

impl Event {
    pub fn new(kind: Kind, dedupe: impl Into<String>, title: impl Into<String>, body: impl Into<String>) -> Self {
        Event {
            kind,
            at: db::now(),
            dedupe: dedupe.into(),
            severity: kind.severity(),
            user_id: None,
            user_name: None,
            title: title.into(),
            body: body.into(),
            link: None,
            data: vec![],
            private: vec![],
        }
    }

    /// When the thing itself happened, if that is not now.
    pub fn at(mut self, at: i64) -> Self {
        self.at = at;
        self
    }

    pub fn about(mut self, user_id: impl Into<String>, user_name: impl Into<String>) -> Self {
        self.user_id = Some(user_id.into());
        self.user_name = Some(user_name.into());
        self
    }

    pub fn link(mut self, path: impl Into<String>) -> Self {
        self.link = Some(path.into());
        self
    }

    pub fn severity(mut self, severity: &'static str) -> Self {
        self.severity = severity;
        self
    }

    /// A line every destination may be told.
    pub fn field(mut self, label: &str, value: impl Into<String>) -> Self {
        self.data.push((label.to_string(), value.into()));
        self
    }

    /// A line that names an address or a place: only for a destination that asked for them.
    pub fn private_field(mut self, label: &str, value: impl Into<String>) -> Self {
        self.private.push((label.to_string(), value.into()));
        self
    }
}

/// One event as it was written down, which is what a message is built from.
pub struct Stored {
    pub id: i64,
    pub kind: Kind,
    pub severity: String,
    pub at: i64,
    /// Whose it is, for asking again at send time whether the destination may still be told.
    pub user_id: Option<String>,
    pub user_name: Option<String>,
    pub title: String,
    pub body: String,
    pub link: Option<String>,
    data: Vec<(String, String)>,
    private: Vec<(String, String)>,
}

fn pairs_json(list: &[(String, String)]) -> String {
    Value::Array(list.iter().map(|(k, v)| json!([k, v])).collect()).to_string()
}

fn pairs_of(raw: &str) -> Vec<(String, String)> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string())))
        .collect()
}

/// A message on its way out, the same for every kind of destination; `channels.rs` decides how each one
/// carries it. The only place `private` is ever read, and only when the destination asked for it.
#[derive(Clone)]
pub struct Message {
    pub kind: Kind,
    pub at: i64,
    pub title: String,
    pub body: String,
    pub link: Option<String>,
    pub severity: String,
    /// Whose it is, by name. A destination is told who, never the Jellyfin id.
    pub user: Option<String>,
    pub fields: Vec<(String, String)>,
}

impl Message {
    /// The body, every field and the link as one piece of text, for the destinations that take only that. The title is not
    /// in it: every destination has a place of its own for one.
    pub fn text(&self) -> String {
        let mut out = self.body.clone();
        for (label, value) in &self.fields {
            out.push_str(&format!("\n{label}: {value}"));
        }
        if let Some(link) = &self.link {
            out.push_str(&format!("\n{link}"));
        }
        out
    }
}

/// What one event says. `with_addresses` is the per-destination switch: without it, nothing an address or
/// a coordinate was put in can appear, because `private` is not read at all.
pub fn message(e: &Stored, with_addresses: bool, public_url: Option<&str>) -> Message {
    let mut fields = e.data.clone();
    if with_addresses {
        fields.extend(e.private.iter().cloned());
    }
    let link = e.link.as_ref().and_then(|path| {
        let base = public_url?.trim_end_matches('/');
        (!base.is_empty()).then(|| format!("{base}{path}"))
    });
    Message { kind: e.kind, at: e.at, title: e.title.clone(), body: e.body.clone(), link, severity: e.severity.clone(), user: e.user_name.clone(), fields }
}

// ---------------------------------------------------------------- destinations

// Deliberately neither `Debug` nor `Serialize`: a Discord webhook URL *is* its credential, so the address
// is as much a secret as the key beside it and there must be no way to print or send one by accident.
pub struct Target {
    pub id: i64,
    pub channel: Channel,
    pub name: String,
    url: String,
    secret: String,
    pub topic: Option<String>,
    /// What this kind of destination needs beyond the three above: only mail has any (`from`, `username`).
    /// Not a secret (the password is `secret`), but not something a page needs either.
    pub options: BTreeMap<String, String>,
    /// `None` = the server's own destination; otherwise the person it belongs to.
    pub owner_id: Option<String>,
    pub events: Vec<String>,
    pub with_addresses: bool,
    pub min_severity: String,
    pub accept_invalid_certs: bool,
    pub enabled: bool,
    pub created_at: i64,
}

/// A destination of the given kind at `url`, for the tests of the channels that talk to one.
#[cfg(test)]
pub(crate) fn test_target(channel: Channel, url: &str) -> Target {
    Target {
        id: 1, channel, name: "QA".into(), url: url.into(), secret: "s3cret-token".into(), topic: None, options: BTreeMap::new(), owner_id: None,
        events: vec![], with_addresses: false, min_severity: INFO.into(), accept_invalid_certs: false, enabled: true, created_at: 0,
    }
}

impl Target {
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn secret(&self) -> &str {
        &self.secret
    }

    /// One of the extra fields this kind of destination asked for, or "" when it was never given.
    pub fn option(&self, key: &str) -> &str {
        self.options.get(key).map(String::as_str).unwrap_or_default()
    }

    pub fn wants(&self, kind: Kind) -> bool {
        self.events.iter().any(|e| e == kind.key())
    }

    /// Host and port only, and the last thing that could be read as a name, never the token. Which
    /// topic, which chat and which mailbox are shown because otherwise two destinations of a kind read
    /// the same; a Pushover user key is not, because it is half of what it takes to send.
    pub fn shown(&self) -> String {
        let host = crate::outbound::host_of(&self.url);
        let topic = self.topic.as_deref().filter(|t| !t.is_empty());
        match (topic, self.channel) {
            (Some(to), Channel::Email) => format!("{to} via {host}"),
            (Some(topic), Channel::Ntfy | Channel::Telegram) => format!("{host}/{topic}"),
            _ => format!("{host}/…"),
        }
    }

    /// As [`Target::shown`], for somebody whose destination this is not: an ntfy topic is the whole credential on a
    /// server that takes any, so only its first letters are shown, enough to tell two apart.
    fn shown_to_others(&self) -> String {
        match (self.channel, self.topic.as_deref()) {
            (Channel::Ntfy, Some(topic)) => format!("{}/{}…", crate::outbound::host_of(&self.url), topic.chars().take(3).collect::<String>()),
            _ => self.shown(),
        }
    }
}

fn read_target(r: &crate::db::rusqlite::Row) -> crate::db::rusqlite::Result<Option<Target>> {
    let channel: String = r.get(1)?;
    let Some(channel) = Channel::from_key(&channel) else { return Ok(None) }; // a kind from a newer FinStats
    let events: String = r.get(7)?;
    Ok(Some(Target {
        id: r.get(0)?,
        channel,
        name: r.get(2)?,
        url: r.get(3)?,
        secret: r.get(4)?,
        topic: r.get(5)?,
        owner_id: r.get(6)?,
        events: serde_json::from_str(&events).unwrap_or_default(),
        with_addresses: r.get(8)?,
        min_severity: r.get(9)?,
        accept_invalid_certs: r.get(10)?,
        enabled: r.get(11)?,
        created_at: r.get(12)?,
        options: serde_json::from_str(&r.get::<_, String>(13)?).unwrap_or_default(),
    }))
}

const TARGET_COLS: &str = "id, kind, name, url, secret, topic, owner_id, events, with_addresses, min_severity, accept_invalid_certs, enabled, created_at, options";

fn load(conn: &Connection) -> Result<Vec<Target>> {
    let mut stmt = conn.prepare(&format!("SELECT {TARGET_COLS} FROM notify_targets ORDER BY id"))?;
    let rows = stmt.query_map([], read_target)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().flatten().collect())
}

/// One reading of the destinations into memory at a time ([`reload`]).
static LOADING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Read the destinations into memory: at start-up and after every change. The bus asks memory, never the
/// database, because `raise` is called from inside transactions that are already holding a connection.
pub async fn reload(app: &App) -> Result<()> {
    let _one = LOADING.lock().await;
    let rows = app.db.call(|c| load(c)).await?;
    *app.notify_targets.write().unwrap() = Arc::new(rows.into_iter().map(Arc::new).collect());
    Ok(())
}

pub fn all(app: &App) -> Arc<Vec<Arc<Target>>> {
    app.notify_targets.read().unwrap().clone()
}

/// Is any of these destinations switched on and asking for this kind of event?
fn anyone_wants(targets: &[Arc<Target>], kind: Kind) -> bool {
    targets.iter().any(|t| t.enabled && t.wants(kind))
}

// ---------------------------------------------------------------- who gets what

/// Everything the fan-out needs besides the event itself: the destinations, and what each personal one's
/// owner is allowed to see. Built once per scan, so a whole security rescan costs one read.
pub struct Fanout {
    pub targets: Arc<Vec<Arc<Target>>>,
    /// The owner of a personal destination → what they may see; absent when they may not sign in at all.
    pub perms: HashMap<String, Perms>,
}

impl Fanout {
    /// Is there any destination at all that would want this? An install with no destinations (most of
    /// them) must not be writing a row every time a play starts, so nothing is recorded that nothing
    /// wants. A destination added later is only ever told about what happens after it exists anyway.
    pub fn anyone_wants(&self, kind: Kind) -> bool {
        anyone_wants(&self.targets, kind)
    }

    pub fn of(conn: &Connection, app: &App) -> Result<Fanout> {
        Fanout::build(conn, all(app), &app.settings())
    }

    pub fn build(conn: &Connection, targets: Arc<Vec<Arc<Target>>>, settings: &Settings) -> Result<Fanout> {
        let mut perms = HashMap::new();
        for owner in targets.iter().filter_map(|t| t.owner_id.clone()) {
            if perms.contains_key(&owner) {
                continue;
            }
            let is_admin: Option<bool> =
                // Disabled or deleted in Jellyfin: signed out everywhere (`auth::resolve_session_in`), and told nothing.
                conn.query_row("SELECT is_admin FROM users WHERE id = ?1 AND is_disabled = 0 AND removed = 0", [&owner], |r| r.get(0)).optional()?;
            let Some(is_admin) = is_admin else { continue };
            let grants = crate::auth::stored_grants(conn, &owner)?;
            if let Some(p) = crate::auth::effective(is_admin, &grants, settings) {
                perms.insert(owner, p);
            }
        }
        Ok(Fanout { targets, perms })
    }
}

/// May this destination be told about this event? Pure, and the whole rule in one place: the same event,
/// destination and permissions always decide the same way.
pub fn wanted_by(t: &Target, kind: Kind, severity: &str, at: i64, about: Option<&str>, owner: Option<Perms>) -> bool {
    if !t.enabled || !t.wants(kind) || rank(severity) < rank(&t.min_severity) {
        return false;
    }
    // Nothing that happened before a destination existed: adding one is not a way to be sent the year.
    if at < t.created_at {
        return false;
    }
    // Somebody's own thing goes to their own destinations and nowhere else, the server's included.
    if kind.need() == Need::Owner && (t.owner_id.is_none() || t.owner_id.as_deref() != about) {
        return false;
    }
    let Some(owner_id) = &t.owner_id else { return true }; // the server's own destination
    let Some(perms) = owner else { return false }; // somebody who may not even sign in
    // "Be sent notifications" taken away: their destinations go quiet, which they could no longer do themselves.
    if !perms.notify {
        return false;
    }
    let own = about.is_some_and(|u| u == owner_id);
    match kind.need() {
        Need::Anyone => true,
        Need::Person => own || perms.see_everyone,
        Need::Place => own || (perms.see_everyone && perms.see_network),
        Need::SignIns => own || (perms.see_everyone && perms.see_network && perms.see_server),
        Need::Server => perms.see_server && perms.manage,
        Need::Owner => own,
    }
}

/// At send time: `None` = no longer to be sent (switched off, or its owner may no longer see it, since a
/// delivery can wait an hour between tries), else whether the addresses go with it. "Include addresses"
/// is the owner's wish; on a personal destination it also takes `see_network`, as it does in FinStats.
pub fn deliverable(t: &Target, e: &Stored, owner: Option<Perms>) -> Option<bool> {
    if !wanted_by(t, e.kind, &e.severity, e.at, e.user_id.as_deref(), owner) {
        return None;
    }
    Some(t.with_addresses && (t.owner_id.is_none() || owner.is_some_and(|p| p.see_network)))
}

// ---------------------------------------------------------------- raising one

/// Whether a title that arrived may be told to this destination: on a person's own, only one Jellyfin lets them see
/// (`access.rs`). The server's destinations are the administrators', and every other kind is decided by `wanted_by`.
fn owner_sees_title(conn: &Connection, t: &Target, e: &Event) -> Result<bool> {
    let (Kind::NewItems, Some(owner), Some(item)) = (e.kind, &t.owner_id, e.link.as_deref().and_then(|l| l.strip_prefix("/items/"))) else { return Ok(true) };
    let is_admin: bool = conn.query_row("SELECT is_admin FROM users WHERE id = ?1", [owner], |r| r.get(0)).optional()?.unwrap_or(false);
    crate::access::Access::of(conn, owner, is_admin)?.may_see_item(conn, item)
}

/// `work`, written whole or not at all: a savepoint inside a transaction of the caller's, else a transaction of its own.
/// That one is IMMEDIATE, as every one that writes must be: a savepoint alone begins as a read, and work that looks before
/// it writes then fails at once when another write came between the two.
pub(crate) fn whole<T>(conn: &Connection, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let (begin, keep, undo) = match conn.is_autocommit() {
        true => ("BEGIN IMMEDIATE", "COMMIT", "ROLLBACK"),
        false => ("SAVEPOINT whole", "RELEASE whole", "ROLLBACK TO whole; RELEASE whole"),
    };
    conn.execute_batch(begin)?;
    let done = work().and_then(|v| {
        conn.execute_batch(keep)?;
        Ok(v)
    });
    if done.is_err() {
        // A full disk may have ended the transaction already, and then there is nothing to go back over.
        let _ = conn.execute_batch(undo);
    }
    done
}

/// Write an event down and queue it for every destination that wants it, or neither. `false` when it was already
/// known, which is the normal answer, because most sources re-derive the same events every pass.
pub fn raise_in(conn: &Connection, f: &Fanout, e: &Event) -> Result<bool> {
    if !f.anyone_wants(e.kind) {
        return Ok(false); // nobody is listening: nothing to write down
    }
    whole(conn, || raise_whole(conn, f, e))
}

fn raise_whole(conn: &Connection, f: &Fanout, e: &Event) -> Result<bool> {
    let now = db::now();
    let historic = now - e.at > HISTORIC_S;
    let inserted = conn.prepare_cached(
        "INSERT OR IGNORE INTO notify_events(kind, severity, at, created_at, dedupe, user_id, user_name, title, body, link, data, private, historic)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?
    .execute(params![
        e.kind.key(), e.severity, e.at, now, e.dedupe, e.user_id, e.user_name, e.title, e.body, e.link,
        pairs_json(&e.data), pairs_json(&e.private), historic
    ])?;
    if inserted == 0 {
        return Ok(false);
    }
    if historic {
        return Ok(true); // recorded, and nobody is told: it is history, not news
    }
    let event_id = conn.last_insert_rowid();
    // Only for one that still exists: memory may hold a destination for a moment after it was removed.
    let mut queue = conn.prepare_cached(
        "INSERT OR IGNORE INTO notify_deliveries(event_id, target_id, state, next_at) SELECT ?1, id, 'queued', ?3 FROM notify_targets WHERE id = ?2",
    )?;
    for t in f.targets.iter() {
        let owner = t.owner_id.as_ref().and_then(|o| f.perms.get(o)).copied();
        if wanted_by(t, e.kind, e.severity, e.at, e.user_id.as_deref(), owner) && owner_sees_title(conn, t, e)? {
            queue.execute(params![event_id, t.id, now])?;
        }
    }
    Ok(true)
}

/// The same, for the callers that are not already holding a connection. Never fails a caller: a
/// notification that cannot be written is a line in the log, not a reason for the thing itself to fail.
pub async fn raise(app: &App, e: Event) -> bool {
    // Asked of memory before the database is touched at all: on an install with no destinations this is
    // the whole cost of a play beginning.
    if !anyone_wants(&all(app), e.kind) {
        return false;
    }
    let app2 = app.clone();
    let done = app.db.call(move |c| {
        let f = Fanout::of(c, &app2)?;
        raise_in(c, &f, &e)
    }).await;
    match done {
        Ok(true) => {
            app.notify_wake.notify_one();
            true
        }
        Ok(false) => false,
        Err(err) => {
            tracing::warn!("could not write a notification: {err:#}");
            false
        }
    }
}

// ---------------------------------------------------------------- the small ones, raised from anywhere

/// One a day per thing that went wrong: a job that fails every quarter of an hour must not be a message
/// every quarter of an hour, and the Tasks card says the rest.
fn daily(prefix: &str, what: &str) -> String {
    format!("notify:{prefix}:{what}:{}", db::now() / 86_400)
}

/// What a background job is called, for somebody who never reads the log. The Tasks card in Settings
/// says the same things in the same words.
fn task_label(id: &str) -> &str {
    match id {
        "sync_users" => "Reading the users",
        "sync_libraries" => "Reading the library",
        "sync_events" => "Reading the server log",
        "sync_server" => "Reading the server details",
        "sync_userdata" => "Reading watched and favourites",
        "sync_changes" => "Reading what changed in Jellyfin",
        "sync_upcoming" => "Reading the Sonarr and Radarr calendars",
        "sync_requests" => "Reading the requests from Seerr",
        "sync_grabs" => "Reading the download history",
        "import" => "The Jellystat import",
        "import_streamystats" => "The Streamystats import",
        "import_tautulli" => "The Tautulli import",
        "restore" => "Restoring a backup",
        "backup" => "Writing a backup",
        "geoip" => "The geolocation database",
        "people_images" => "Fetching missing portraits",
        other => other,
    }
}

// Settings is one section on screen at a time, so every link below names the section that holds the
// thing it is about: bare `/settings` would land on the first one and leave the reader to look.

/// A background job ended in an error.
pub async fn task_failed(app: &App, id: &str, error: &str) {
    raise(app, task_failed_event(id, error)).await;
}

fn task_failed_event(id: &str, error: &str) -> Event {
    Event::new(
        Kind::TaskFailed,
        daily("task", id),
        format!("{} failed", task_label(id)),
        format!("{} ended in an error. FinStats will try again on its own schedule.", task_label(id)),
    )
    .field("Job", id.to_string())
    .field("Error", error.chars().take(400).collect::<String>())
    .link("/settings/system")
}

/// A backup could not be written. The one kind of failure that quietly costs you everything.
pub async fn backup_failed(app: &App, error: &str) {
    raise(app, backup_failed_event(error)).await;
}

fn backup_failed_event(error: &str) -> Event {
    Event::new(
        Kind::BackupFailed,
        daily("backup", "write"),
        "A backup could not be written",
        "FinStats could not write its automatic backup. Check the FinStats log and the data folder.",
    )
    .field("Error", error.chars().take(400).collect::<String>())
    .link("/settings/backups")
}

/// What was last said about a service: whether it was down, when that was, and when it was last said to be down.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Told {
    down: bool,
    at: i64,
    last_down: Option<i64>,
}

/// Whether to say how a service is now, or when to look again.
#[derive(Debug, PartialEq)]
enum Say {
    Now,
    At(i64),
    Nothing,
}

/// The least time between two messages that one service is down.
const OUTAGE_EVERY_S: i64 = 3_600;

fn say(told: Option<Told>, down: bool, now: i64) -> Say {
    let Some(told) = told else { return Say::Now };
    // A clock set back leaves moments in the future: they count as now, or they would hold everything until they came.
    let since = |at: i64| now - at.min(now);
    match (told.down, down) {
        (true, false) => Say::Now,
        (false, true) => match told.last_down.map_or(OUTAGE_EVERY_S, since) {
            s if s >= OUTAGE_EVERY_S => Say::Now,
            s => Say::At(now + OUTAGE_EVERY_S - s),
        },
        // The same again: news only as the next outage, where nobody saw the end of the last (FinStats was off).
        _ if since(told.at) >= OUTAGE_EVERY_S => Say::Now,
        _ => Say::Nothing,
    }
}

/// How a service is, as far as FinStats knows, and when to say so where it could not be said at once.
#[derive(Debug, Clone, PartialEq)]
pub struct Outage {
    what: String,
    down: Option<String>,
    held: Option<i64>,
}

/// What was last said about this service, from the history of notifications: a restart does not forget it.
fn told_of(conn: &Connection, name: &str) -> Result<Option<Told>> {
    let (down, back) = (outage_key("down", name), outage_key("back", name));
    let last = |prefix: &str| -> Result<Option<i64>> {
        Ok(conn.prepare_cached("SELECT MAX(at) FROM notify_events WHERE dedupe > ?1 || ':' AND dedupe < ?1 || ';'")?.query_row([prefix], |r| r.get(0))?)
    };
    let (last_down, last_back) = (last(&down)?, last(&back)?);
    let is_down = last_down > last_back
        || (last_down.is_some() && last_down == last_back && conn.query_row(
            "SELECT kind = 'service_down' FROM notify_events WHERE (dedupe > ?1 || ':' AND dedupe < ?1 || ';') OR (dedupe > ?2 || ':' AND dedupe < ?2 || ';') ORDER BY at DESC, id DESC LIMIT 1",
            params![down, back],
            |r| r.get(0),
        )?);
    Ok(last_down.max(last_back).map(|at| Told { down: is_down, at, last_down }))
}

/// Whether the last word about this service was that it does not answer, for whoever watches it to ask at start-up: the
/// "answering again" is owed by the process that sees it answer, not only by the one that said it did not.
pub async fn told_down(app: &App, name: &str) -> bool {
    let name = name.to_string();
    match app.db.call(move |c| told_of(c, &name)).await {
        Ok(told) => told.is_some_and(|t| t.down),
        Err(e) => {
            tracing::debug!("could not read what was last said about a service: {e:#}");
            false
        }
    }
}

/// How each service is, whatever a thread that panicked while holding the lock left of it.
fn outages(app: &App) -> std::sync::MutexGuard<'_, HashMap<String, Outage>> {
    app.outages.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn outage_key(prefix: &str, name: &str) -> String {
    format!("notify:{prefix}:{name}")
}

/// Says what was held back, where its hour is over and it still holds. When the next is due, if any is.
async fn outages_held(app: &App) -> Option<i64> {
    let held = |app: &App| -> Vec<(String, i64)> { outages(app).iter().filter_map(|(n, o)| Some((n.clone(), o.held?))).collect() };
    let mut raised = false;
    for (name, _) in held(app) {
        raised |= tell_outage(app, &name).await;
    }
    // Only for something to send: the sender asks this on every pass, and woken by its own asking it would never sleep.
    if raised {
        app.notify_wake.notify_one();
    }
    held(app).into_iter().map(|(_, at)| at).min()
}

/// A service taken away, renamed or switched off in Settings: nothing more is said about it under that name.
pub fn forget_service(app: &App, name: &str) {
    outages(app).remove(name);
}

/// Something FinStats reads from stopped answering, or started again. At most one pair of messages an hour, and the last
/// word is always how it is: an outage inside the hour of the one before is told when the hour is over, if it lasts.
pub async fn service_state(app: &App, name: &str, what: &str, down: Option<&str>) {
    let now = Outage { what: what.to_string(), down: down.map(str::to_string), held: None };
    outages(app).insert(name.to_string(), now);
    let raised = tell_outage(app, name).await;
    let held = outages(app).get(name).is_some_and(|o| o.held.is_some());
    // A message to send, or another moment for the sender to wake at. Neither where nobody listens.
    if raised || held {
        app.notify_wake.notify_one();
    }
}

/// Says how a service is, if it is time to, and notes when to look again if it is not. Whether a message was raised:
/// waking the sender is the caller's, because the sender is one of the callers.
async fn tell_outage(app: &App, name: &str) -> bool {
    let targets = all(app);
    if !(anyone_wants(&targets, Kind::ServiceDown) || anyone_wants(&targets, Kind::ServiceBack)) {
        return false;
    }
    let current = |app: &App| outages(app).get(name).cloned();
    let Some(outage) = current(app) else { return false };
    let (app2, name2, is) = (app.clone(), name.to_string(), outage.clone());
    let done = app
        .db
        .call(move |c| {
            let f = Fanout::of(c, &app2)?;
            whole(c, || {
                let said = say(told_of(c, &name2)?, is.down.is_some(), db::now());
                let raised = said == Say::Now && raise_service_state(c, &f, &name2, &is.what, is.down.as_deref())?;
                Ok((said, raised))
            })
        })
        .await;
    let raised = matches!(done, Ok((_, true)));
    let held = match done {
        Ok((Say::At(at), _)) => Some(at),
        Ok(_) => None,
        Err(e) => {
            tracing::warn!("could not write a notification: {e:#}");
            Some(db::now() + 60)
        }
    };
    // Unless it changed meanwhile: whoever changed it has said so, or is about to.
    if let Some(o) = outages(app).get_mut(name).filter(|o| (&o.what, &o.down) == (&outage.what, &outage.down)) {
        o.held = held;
    }
    raised
}

/// Raises how a service is now. Called inside the caller's transaction (`whole`), so the number is this notice's alone.
fn raise_service_state(conn: &Connection, f: &Fanout, name: &str, what: &str, down: Option<&str>) -> Result<bool> {
    let nth: i64 = conn.query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM notify_events", [], |r| r.get(0))?;
    raise_in(conn, f, &service_state_event(name, what, down, nth))
}

fn service_state_event(name: &str, what: &str, down: Option<&str>, nth: i64) -> Event {
    // Told apart by a number no earlier notice has (the caller's, one past the newest row): `say` decides how often, not
    // the key. By the moment, two in one thousandth of a second were one, and the second was dropped unsaid.
    let key = |prefix: &str| format!("{}:{nth}", outage_key(prefix, name));
    let event = match down {
        Some(error) => Event::new(
            Kind::ServiceDown,
            key("down"),
            format!("{name} is not answering"),
            format!("FinStats cannot read from {name} ({what})."),
        )
        .field("Error", error.chars().take(400).collect::<String>()),
        None => Event::new(Kind::ServiceBack, key("back"), format!("{name} is answering again"), format!("FinStats can read from {name} ({what}) again.")),
    };
    event.field("Connection", name.to_string()).link("/settings/connections")
}

/// The message "Test" sends: proof that a destination works, with a link back to where it was set up.
fn test_event(user_name: &str, destination: &str) -> Stored {
    Stored {
        id: 0,
        kind: Kind::Test,
        severity: INFO.to_string(),
        at: db::now(),
        user_id: None,
        user_name: Some(user_name.to_string()),
        title: "FinStats is connected".to_string(),
        body: format!("A test message from FinStats, sent by {user_name}. If you are reading this, this destination works."),
        link: Some("/settings/notifications".to_string()),
        data: vec![("Destination".to_string(), destination.to_string())],
        private: vec![],
    }
}

// ---------------------------------------------------------------- sending

/// How long to wait before trying a delivery again, by how many attempts have already failed.
/// `None` gives up: five attempts over about eight hours is long enough for anything that is coming back.
pub fn backoff(attempts: i64) -> Option<i64> {
    match attempts {
        1 => Some(30),
        2 => Some(120),
        3 => Some(600),
        4 => Some(3_600),
        _ => None,
    }
}

/// One delivery waiting to go out, with the event it is about.
pub struct Due {
    pub event: Stored,
    pub target_id: i64,
    pub attempts: i64,
}

/// The kinds this version knows, for SQL. One it does not (a database from a newer FinStats) stays in the queue untouched,
/// and in nobody's way.
fn known_kinds() -> String {
    json!(Kind::ALL.map(Kind::key)).to_string()
}

/// The next delivery due at each destination but the `busy` ones: the most severe first, since a destination sends a few
/// a minute, and a flood of warnings queued first kept a real alert waiting behind them.
fn due(conn: &Connection, now: i64, busy: &[i64]) -> Result<Vec<Due>> {
    let severest = severest_first("e.severity");
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT e.id, e.kind, e.severity, e.at, e.user_name, e.title, e.body, e.link, e.data, e.private, d.target_id, d.attempts, e.user_id
         FROM (SELECT d.event_id, d.target_id, d.attempts, ROW_NUMBER() OVER (PARTITION BY d.target_id ORDER BY {severest}, d.next_at, d.event_id) AS turn
               FROM notify_deliveries d JOIN notify_events e ON e.id = d.event_id
               WHERE d.state = 'queued' AND d.next_at <= ?1 AND d.target_id NOT IN (SELECT value FROM json_each(?2)) AND e.kind IN (SELECT value FROM json_each(?3))) d
         JOIN notify_events e ON e.id = d.event_id
         WHERE d.turn = 1 ORDER BY {severest}, d.target_id"
    ))?;
    let rows = stmt
        .query_map(params![now, json!(busy).to_string(), known_kinds()], |r| {
            let kind: String = r.get(1)?;
            let (data, private): (String, String) = (r.get(8)?, r.get(9)?);
            Ok(Due {
                event: Stored {
                    id: r.get(0)?,
                    kind: Kind::from_key(&kind).unwrap_or(Kind::Test),
                    severity: r.get(2)?,
                    at: r.get(3)?,
                    user_id: r.get(12)?,
                    user_name: r.get(4)?,
                    title: r.get(5)?,
                    body: r.get(6)?,
                    link: r.get(7)?,
                    data: pairs_of(&data),
                    private: pairs_of(&private),
                },
                target_id: r.get(10)?,
                attempts: r.get(11)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// When the next queued delivery is due at any destination but the `busy` ones, so the loop can sleep until then instead
/// of asking every second.
fn next_due_at(conn: &Connection, busy: &[i64]) -> Result<Option<i64>> {
    Ok(conn.query_row(
        "SELECT MIN(d.next_at) FROM notify_deliveries d JOIN notify_events e ON e.id = d.event_id
         WHERE d.state = 'queued' AND d.target_id NOT IN (SELECT value FROM json_each(?1)) AND e.kind IN (SELECT value FROM json_each(?2))",
        params![json!(busy).to_string(), known_kinds()],
        |r| r.get(0),
    )?)
}

/// How long to sleep when the next thing to do is at `next`: never past five minutes, never a busy loop.
fn sleep_until(next: Option<i64>) -> Duration {
    Duration::from_secs(next.map_or(300, |at| (at - db::now()).clamp(1, 300) as u64))
}

/// How a destination is doing, after a message to it: when it last took one, or what went wrong since.
fn note_target(conn: &Connection, id: i64, now: i64, error: Option<&str>) -> Result<()> {
    match error {
        None => conn.execute("UPDATE notify_targets SET last_ok_at = ?2, last_error = NULL WHERE id = ?1", params![id, now])?,
        Some(e) => conn.execute("UPDATE notify_targets SET last_error = ?2 WHERE id = ?1", params![id, e])?,
    };
    Ok(())
}

/// Note how one delivery went, and how the destination is doing. `Ok` means it was accepted.
fn record(conn: &Connection, event_id: i64, target_id: i64, attempts: i64, outcome: Outcome) -> Result<()> {
    let now = db::now();
    match outcome {
        Ok(()) => {
            conn.execute("UPDATE notify_deliveries SET state = 'sent', attempts = ?3, sent_at = ?4, error = NULL WHERE event_id = ?1 AND target_id = ?2", params![event_id, target_id, attempts, now])?;
            note_target(conn, target_id, now, None)?;
        }
        Err((message, retry_after)) => {
            // A destination that asked for a delay gets it in place of the usual step; the ladder still
            // decides when it is given up on.
            let wait = backoff(attempts).map(|step| retry_after.filter(|s| *s > 0).map_or(step, |s| s.min(3_600)));
            match wait {
                Some(wait) => conn.execute(
                    "UPDATE notify_deliveries SET attempts = ?3, next_at = ?4, error = ?5 WHERE event_id = ?1 AND target_id = ?2",
                    params![event_id, target_id, attempts, now + wait, message],
                )?,
                None => conn.execute(
                    "UPDATE notify_deliveries SET state = 'failed', attempts = ?3, error = ?4 WHERE event_id = ?1 AND target_id = ?2",
                    params![event_id, target_id, attempts, message],
                )?,
            };
            note_target(conn, target_id, now, Some(&message))?;
        }
    }
    Ok(())
}

/// How many of this minute a destination has already used. A busy evening must not get a webhook
/// rate-limited into silence, so the rest simply wait for the next minute.
fn over_the_minute<K: std::hash::Hash + Eq>(used: &mut HashMap<K, (i64, usize)>, key: K, now: i64) -> bool {
    let minute = now / 60;
    let slot = used.entry(key).or_insert((minute, 0));
    if slot.0 != minute {
        *slot = (minute, 0);
    }
    if slot.1 >= PER_MINUTE {
        return true;
    }
    slot.1 += 1;
    false
}

/// How long one message may take to go out, end to end: a destination that takes the connection and never answers is
/// given up on in seconds, not in reqwest's fifteen. A letter is several exchanges with a mail server.
pub(crate) const SEND_TIMEOUT: Duration = Duration::from_secs(5);
const MAIL_TIMEOUT: Duration = Duration::from_secs(30);
/// A destination that timed out this many times in a row is not tried for a while, and costs nobody anything meanwhile.
const TIMEOUTS_TO_PAUSE: u32 = 3;
const PAUSE_S: i64 = 600;
/// How long a destination rests when what happened to its message could not be written down.
const HOLD_S: i64 = 10;

/// What the sender remembers between messages: each destination's minute, and how many times in a row it timed out.
#[derive(Default)]
pub struct Sending {
    used: HashMap<i64, (i64, usize)>,
    /// Timeouts in a row, and until when the destination is left alone.
    timeouts: HashMap<i64, (u32, i64)>,
    /// How a send went that could not be written down (a full disk), by event and destination: written when it can be,
    /// and never sent a second time.
    unwritten: HashMap<(i64, i64), (i64, Outcome)>,
    /// Destinations left alone until a moment because something about them could not be written.
    held: HashMap<i64, i64>,
}

/// How a send went: accepted, or why not and how long it asked to be left alone.
type Outcome = std::result::Result<(), (String, Option<i64>)>;

impl Sending {
    /// Note how a send went; true when this destination is now to be left alone for a while.
    fn timed_out(&mut self, target_id: i64, timed_out: bool, now: i64) -> bool {
        if !timed_out {
            self.timeouts.remove(&target_id);
            return false;
        }
        let slot = self.timeouts.entry(target_id).or_insert((0, 0));
        slot.0 += 1;
        if slot.0 >= TIMEOUTS_TO_PAUSE {
            *slot = (0, now + PAUSE_S);
            return true;
        }
        false
    }

    /// The destinations that rest now, and when the first of them may be tried again.
    fn resting(&self, now: i64) -> (Vec<i64>, Option<i64>) {
        let held = self.held.iter().filter(|(_, until)| **until > now);
        (held.clone().map(|(id, _)| *id).collect(), held.map(|(_, until)| *until).min())
    }

    fn paused_until(&self, target_id: i64, now: i64) -> Option<i64> {
        self.timeouts.get(&target_id).map(|t| t.1).filter(|until| *until > now)
    }
}

/// Everything queued that is due, sent once each. Returns when there is nothing left to do now. Every destination has
/// one message on its way at a time and all of them go side by side (there are at most `MAX_TARGETS`), so one that is
/// slow, or never answers, holds up only itself; and each one's next message is chosen when it is free, so an alert
/// raised meanwhile goes before the rest of its queue.
async fn drain(app: &App, sending: &mut Sending) {
    let shared = std::sync::Mutex::new(std::mem::take(sending));
    drain_side_by_side(app, &shared).await;
    *sending = shared.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
}

async fn drain_side_by_side(app: &App, sending: &std::sync::Mutex<Sending>) {
    use futures_util::StreamExt;
    let mut running = futures_util::stream::FuturesUnordered::new();
    let mut busy: Vec<i64> = vec![];
    loop {
        let now = db::now();
        let (mut skip, rested) = locked(sending).resting(now);
        skip.extend(&busy);
        let mut next = None;
        match app.db.call(move |c| Ok((due(c, now, &skip)?, next_due_at(c, &skip)?))).await {
            Ok((ready, _)) if !ready.is_empty() => match who_may_be_told(app).await {
                Ok(fanout) => {
                    for item in ready {
                        busy.push(item.target_id);
                        running.push(send_one(app, item, fanout.clone(), sending));
                    }
                    continue; // and when the next one is due, for those still free
                }
                Err(e) => tracing::warn!("could not read who may be told what: {e:#}"),
            },
            Ok((_, at)) => next = at.into_iter().chain(rested).min(),
            Err(e) => tracing::warn!("could not read the notification queue: {e:#}"),
        }
        if running.is_empty() {
            return;
        }
        tokio::select! {
            Some(free) = running.next() => busy.retain(|id| *id != free),
            _ = app.notify_wake.notified() => {}
            _ = tokio::time::sleep(sleep_until(next)) => {}
        }
    }
}

fn locked(sending: &std::sync::Mutex<Sending>) -> std::sync::MutexGuard<'_, Sending> {
    sending.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Write something down about a destination. What cannot be written (a full disk) is as due as before, so the destination
/// rests a moment rather than being gone round again and again.
async fn noted(app: &App, sending: &std::sync::Mutex<Sending>, target_id: i64, write: impl FnOnce(&Connection) -> Result<()> + Send + 'static) -> bool {
    match app.db.call(move |c| write(c)).await {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("could not note how a notification went: {e:#}");
            locked(sending).held.insert(target_id, db::now() + HOLD_S);
            false
        }
    }
}

/// The destinations as they are now, and what each personal one's owner may see.
async fn who_may_be_told(app: &App) -> Result<Arc<Fanout>> {
    let (targets, settings) = (all(app), app.settings());
    app.db.call(move |c| Ok(Arc::new(Fanout::build(c, targets, &settings)?))).await
}

/// One send, in a task of its own and within its time limit. The sender is one task for every destination, started
/// once: whatever a destination's far end makes go wrong in the code that talks to it (a panic included) is that
/// delivery's failure, never the end of the sender.
async fn send_apart(app: &App, target: &Arc<Target>, msg: Message) -> Result<(), channels::SendError> {
    let limit = if target.channel.is_mail() { MAIL_TIMEOUT } else { SEND_TIMEOUT };
    let (owned_app, owned_target) = (app.clone(), Arc::clone(target));
    let sending = tokio::spawn(crate::i18n::carry(async move { tokio::time::timeout(limit, channels::send(&owned_app, &owned_target, &msg)).await }));
    match sending.await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) => Err(channels::SendError::timed_out(target)),
        Err(e) => {
            tracing::warn!("sending to {} failed inside FinStats: {e}", target.name);
            Err(channels::SendError::of(t(
                "server.channels.decode",
                &[("host", crate::outbound::host_of(target.url()).into()), ("channel", target.channel.title().into())],
            )))
        }
    }
}

/// One delivery, and its destination's id again when that is free for the next. A few timeouts in a row leave the
/// destination alone for a while.
async fn send_one(app: &App, item: Due, fanout: Arc<Fanout>, sending: &std::sync::Mutex<Sending>) -> i64 {
    let (event_id, target_id) = (item.event.id, item.target_id);
    // Sent already, and only the writing down failed.
    let before = locked(sending).unwritten.get(&(event_id, target_id)).cloned();
    if let Some((attempts, outcome)) = before {
        if noted(app, sending, target_id, move |c| whole(c, || record(c, event_id, target_id, attempts, outcome))).await {
            locked(sending).unwritten.remove(&(event_id, target_id));
        }
        return target_id;
    }
    let Some(target) = fanout.targets.iter().find(|t| t.id == target_id).cloned() else {
        // The destination was deleted while this was queued; the row goes with it on the next write.
        noted(app, sending, target_id, move |c| Ok(c.execute("DELETE FROM notify_deliveries WHERE target_id = ?1", [target_id]).map(drop)?)).await;
        return target_id;
    };
    let owner = target.owner_id.as_ref().and_then(|o| fanout.perms.get(o).copied());
    let Some(with_addresses) = deliverable(&target, &item.event, owner) else {
        noted(app, sending, target_id, move |c| Ok(c.execute("DELETE FROM notify_deliveries WHERE event_id = ?1 AND target_id = ?2", params![event_id, target_id]).map(drop)?)).await;
        return target_id;
    };
    let now = db::now();
    let later = {
        let mut s = locked(sending);
        match s.paused_until(target_id, now) {
            Some(until) => Some(until),
            None => over_the_minute(&mut s.used, target_id, now).then_some((now / 60 + 1) * 60),
        }
    };
    if let Some(next) = later {
        // Everything that is due here waits together, and the most severe is first again when it ends.
        noted(app, sending, target_id, move |c| Ok(c.execute("UPDATE notify_deliveries SET next_at = ?2 WHERE target_id = ?1 AND state = 'queued' AND next_at < ?2", params![target_id, next]).map(drop)?)).await;
        return target_id;
    }
    let public_url = app.settings().public_url.clone();
    let msg = message(&item.event, with_addresses, Some(&public_url));
    let outcome = send_apart(app, &target, msg).await;
    let timed_out = outcome.as_ref().err().is_some_and(|e| e.timed_out);
    let paused = locked(sending).timed_out(target_id, timed_out, db::now());
    let attempts = item.attempts + 1;
    let outcome = match outcome {
        Ok(()) => Ok(()),
        Err(e) => {
            tracing::warn!("{} did not take a notification: {}", target.name, e.message);
            Err((e.message, e.retry_after))
        }
    };
    let kept = outcome.clone();
    if !noted(app, sending, target_id, move |c| whole(c, || record(c, event_id, target_id, attempts, outcome))).await {
        locked(sending).unwritten.insert((event_id, target_id), (attempts, kept));
    }
    if paused {
        tracing::warn!("{} timed out {TIMEOUTS_TO_PAUSE} times in a row: not sent to for {} minutes", target.name, PAUSE_S / 60);
    }
    target_id
}

/// The loop that empties the queue: woken when something is raised, and otherwise asleep until the next
/// retry is due. An install with no destinations never wakes at all.
pub async fn run(app: App) {
    let mut sending = Sending::default();
    let mut pruned_at = 0i64;
    loop {
        drain(&app, &mut sending).await;
        if db::now() - pruned_at >= 3_600 {
            pruned_at = db::now();
            let cutoff = pruned_at - KEEP_S;
            if let Err(e) = app.db.call(move |c| Ok(c.execute("DELETE FROM notify_events WHERE created_at < ?1", [cutoff])?)).await {
                tracing::debug!("could not thin out the notification history: {e:#}");
            }
        }
        let held = outages_held(&app).await;
        let (resting, rested) = sending.resting(db::now());
        let next = app.db.call(move |c| next_due_at(c, &resting)).await.ok().flatten().into_iter().chain(rested).chain(held).min();
        tokio::select! {
            _ = app.notify_wake.notified() => {}
            _ = tokio::time::sleep(sleep_until(next)) => {}
        }
    }
}

// ---------------------------------------------------------------- where a personal destination may point

/// A personal destination is somebody else's address that FinStats would be making requests to, so it may
/// only be a public one: otherwise granting the permission would be handing out a way to knock on doors
/// inside the network. Checked when it is saved *and* before every send, because a name that answered
/// publicly yesterday can be pointed at the router today.
pub async fn must_be_public(url: &str) -> Result<()> {
    public_addresses(url).await.map(|_| ())
}

/// The addresses `url`'s host answers, every one of them public, or why not. Public means outside this network's
/// ranges and none of the household's own public addresses (`services::refused`).
pub async fn public_addresses(url: &str) -> Result<Vec<std::net::IpAddr>> {
    public_addresses_outside(url, &crate::services::home()).await
}

async fn public_addresses_outside(url: &str, home: &[std::net::IpAddr]) -> Result<Vec<std::net::IpAddr>> {
    let parsed = reqwest::Url::parse(url).map_err(|_| anyhow!(t("server.notify.bad_url", &[])))?;
    let host = parsed.host_str().ok_or_else(|| anyhow!(t("server.notify.needs_host", &[])))?;
    let port = parsed.port_or_known_default().unwrap_or(443);
    // One answer for a name that is not found and an address that is inside: two would tell which names exist here.
    let refuse = || anyhow!(t("server.notify.not_public_or_unknown", &[("host", host.into())]));
    // Written as an address, it is that address; an IPv6 one looked up with its brackets was never found at all.
    let addresses: Vec<std::net::IpAddr> = match host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host).parse::<std::net::IpAddr>() {
        Ok(a) => vec![a],
        Err(_) => tokio::net::lookup_host((host, port)).await.map_err(|_| refuse())?.map(|a| a.ip()).collect(),
    };
    if addresses.is_empty() || addresses.iter().any(|a| crate::services::refused(a, home)) {
        return Err(refuse());
    }
    Ok(addresses)
}

// ---------------------------------------------------------------- the address somebody typed

/// What people type, made canonical, and nothing that could aim the request elsewhere or hide a second
/// address inside the first. The path stays (a base path, a Discord webhook's own token); a query stays
/// only for a plain webhook, where some receivers put their key.
pub fn clean_url(input: &str, channel: Channel) -> Result<String> {
    let typed = input.trim();
    if typed.is_empty() {
        bail!(t("server.notify.enter_address", &[]));
    }
    if channel.is_mail() {
        return clean_mail_url(typed);
    }
    let lower = typed.to_ascii_lowercase();
    if lower.contains("://") && !lower.starts_with("http://") && !lower.starts_with("https://") {
        bail!(t("server.notify.http_only", &[]));
    }
    let with_scheme = if lower.contains("://") { typed.to_string() } else { format!("https://{typed}") };
    let parsed = reqwest::Url::parse(&with_scheme).map_err(|_| anyhow!(t("server.notify.bad_url", &[])))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        bail!(t("server.notify.http_only", &[]));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!(t("server.notify.no_login", &[]));
    }
    if parsed.fragment().is_some() {
        bail!(t("server.notify.no_fragment", &[]));
    }
    if parsed.query().is_some() && channel != Channel::Webhook {
        bail!(t("server.notify.no_query", &[]));
    }
    // A service FinStats knows the address of takes that address and no other: a token is for the
    // service it was issued by, and a look-alike host is how it would reach somebody else.
    if let Some(fixed) = channel.fixed_url() {
        let same = parsed.scheme() == "https" && parsed.host_str() == reqwest::Url::parse(fixed).ok().and_then(|f| f.host_str().map(str::to_string)).as_deref();
        if !same || !parsed.path().trim_matches('/').is_empty() {
            bail!(t("server.notify.fixed_url", &[("channel", channel.title().into()), ("url", fixed.into())]));
        }
        return Ok(fixed.to_string());
    }
    let host = parsed.host_str().unwrap_or("");
    // Their address is their token: it is never sent in the clear, and a redirect to https comes after it has left.
    if matches!(channel, Channel::Discord | Channel::Slack) && parsed.scheme() != "https" {
        bail!(t(if channel == Channel::Discord { "server.notify.not_discord" } else { "server.notify.not_slack" }, &[]));
    }
    if channel == Channel::Discord {
        let discord = host == "discord.com" || host == "discordapp.com" || host.ends_with(".discord.com");
        if !discord || !parsed.path().starts_with("/api/webhooks/") {
            bail!(t("server.notify.not_discord", &[]));
        }
        if parsed.path().trim_end_matches('/').split('/').count() < 5 {
            bail!(t("server.notify.discord_no_token", &[]));
        }
    }
    if channel == Channel::Slack {
        if host != "hooks.slack.com" || !parsed.path().starts_with("/services/") {
            bail!(t("server.notify.not_slack", &[]));
        }
        if parsed.path().trim_end_matches('/').split('/').count() < 5 {
            bail!(t("server.notify.slack_no_token", &[]));
        }
    }
    let trimmed = parsed.as_str().trim_end_matches('/').to_string();
    Ok(if trimmed.is_empty() { parsed.to_string() } else { trimmed })
}

/// A mail server, which is a host and a port and nothing else. `smtps://` is encrypted from the first
/// byte and is what a bare host name becomes; `smtp://` must upgrade with STARTTLS before anything is
/// said. There is no third option: FinStats does not send mail, or a password, in the clear.
fn clean_mail_url(typed: &str) -> Result<String> {
    let lower = typed.to_ascii_lowercase();
    if lower.contains("://") && !lower.starts_with("smtp://") && !lower.starts_with("smtps://") {
        bail!(t("server.notify.mail_scheme", &[]));
    }
    let with_scheme = if lower.contains("://") { typed.to_string() } else { format!("smtps://{typed}") };
    let parsed = reqwest::Url::parse(&with_scheme).map_err(|_| anyhow!(t("server.notify.not_mail_url", &[])))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!(t("server.notify.mail_no_login", &[]));
    }
    if !parsed.path().trim_matches('/').is_empty() || parsed.query().is_some() || parsed.fragment().is_some() {
        bail!(t("server.notify.mail_host_port", &[]));
    }
    let host = parsed.host_str().filter(|h| !h.is_empty()).ok_or_else(|| anyhow!(t("server.notify.needs_host", &[])))?;
    let scheme = parsed.scheme();
    Ok(match parsed.port() {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}

/// The one field beside the address and the token, checked the way its own service writes it: an ntfy
/// topic goes in a URL, a Telegram chat is a number, a Pushover key is 30 characters, a mailbox is an
/// address. Refusing a typo here is what saves somebody reading a 400 out of a log.
fn clean_topic(channel: Channel, topic: &str) -> Result<String> {
    let topic = topic.trim();
    if topic.is_empty() {
        bail!(enter_topic(channel));
    }
    match channel {
        Channel::Ntfy => {
            if topic.len() > 64 || !topic.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                bail!(t("server.notify.ntfy_topic", &[]));
            }
        }
        Channel::Telegram => {
            let ok = match topic.strip_prefix('@') {
                // A public channel by name: Telegram's own rule is 5 characters and up, letters and _.
                Some(name) => (5..=64).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                None => {
                    let digits = topic.strip_prefix('-').unwrap_or(topic);
                    !digits.is_empty() && digits.len() <= 20 && digits.chars().all(|c| c.is_ascii_digit())
                }
            };
            if !ok {
                bail!(t("server.notify.telegram_chat", &[]));
            }
        }
        Channel::Pushover => {
            if topic.len() != 30 || !topic.chars().all(|c| c.is_ascii_alphanumeric()) {
                bail!(t("server.notify.pushover_key", &[]));
            }
        }
        Channel::Email => return crate::mail::address(topic),
        _ => bail!(t("server.notify.nothing_to_enter", &[("channel", channel.title().into())])),
    }
    Ok(topic.to_string())
}

/// "Enter the topic", naming the field as the form does.
fn enter_topic(channel: Channel) -> String {
    let what = channel.topic_title().unwrap_or_else(|| t("server.notify.value", &[])).to_lowercase();
    t("server.notify.enter", &[("what", what.into())])
}

// ---------------------------------------------------------------- a refusal about one field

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

impl axum::response::IntoResponse for FormError {
    fn into_response(self) -> axum::response::Response {
        match self.field {
            None => self.error.into_response(),
            Some(field) => (self.error.0, Json(json!({ "error": self.error.1, "field": field }))).into_response(),
        }
    }
}

/// What a handler with a form answers: an `ApiResult` whose refusal may name its field.
pub type FormResult = std::result::Result<Json<Value>, FormError>;

// ---------------------------------------------------------------- API

/// Anyone who may have a destination of their own at all. Administrators always may.
fn gate(user: &AuthUser) -> Result<(), ApiError> {
    if user.is_admin || user.perms.notify { Ok(()) } else { Err(ApiError::not_permitted("be sent notifications")) }
}

fn catalogue() -> Value {
    let events: Vec<Value> = Kind::tickable()
        .map(|k| {
            json!({ "key": k.key(), "label": k.label(), "what": k.what(), "severity": k.severity(),
                    "group": k.group().map(Group::key), "group_label": k.group().map(Group::label),
                    "personal": !matches!(k.need(), Need::Anyone), "own_only": k.need() == Need::Owner })
        })
        .collect();
    let channels: Vec<Value> = Channel::ALL
        .into_iter()
        .map(|c| {
            json!({ "key": c.key(), "label": c.title(), "what": c.what(), "example": c.example(), "fixed_url": c.fixed_url(),
                    "topic_label": c.topic_title(), "topic_help": c.topic_help(), "topic_example": c.topic_example(),
                    "needs_topic": c.needs_topic(), "secret_label": c.secret_label(), "secret_required": c.secret_required(),
                    "extras": c.extras().iter().map(|e| json!({ "key": e.key, "label": e.title(), "help": e.help_text(), "example": e.example, "required": e.required })).collect::<Vec<_>>() })
        })
        .collect();
    json!({ "events": events, "channels": channels, "severities": SEVERITIES, "groups": Group::ALL.map(|g| json!({ "key": g.key(), "label": g.label() })) })
}

/// One destination as the page sees it: never the address, never the secret, and somebody else's topic (an ntfy topic,
/// a Pushover user key) only to its owner, an administrator reading the list included.
fn target_row(r: &crate::db::rusqlite::Row, caller: &str) -> crate::db::rusqlite::Result<Option<Value>> {
    let Some(t) = read_target(r)? else { return Ok(None) };
    let (last_ok_at, last_error): (Option<i64>, Option<String>) = (r.get(14)?, r.get(15)?);
    let owner_name: Option<String> = r.get(16)?;
    let theirs = t.owner_id.as_deref().is_some_and(|o| o != caller);
    Ok(Some(json!({
        "id": t.id, "kind": t.channel.key(), "label": t.channel.label(), "name": t.name, "shown": if theirs { t.shown_to_others() } else { t.shown() },
        "scope": if t.owner_id.is_some() { "me" } else { "server" }, "owner_id": t.owner_id, "owner_name": owner_name,
        "topic": if theirs { None } else { t.topic.clone() }, "topic_hidden": theirs && t.topic.is_some(), "options": t.options, "has_secret": !t.secret.is_empty(), "events": t.events, "with_addresses": t.with_addresses,
        "min_severity": t.min_severity, "accept_invalid_certs": t.accept_invalid_certs, "enabled": t.enabled,
        "created_at": t.created_at, "last_ok_at": last_ok_at, "last_error": last_error,
    })))
}

fn targets_json(conn: &Connection, only_owner: Option<&str>, caller: &str) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {}, t.last_ok_at, t.last_error, u.name FROM notify_targets t LEFT JOIN users u ON u.id = t.owner_id
         WHERE ?1 IS NULL OR t.owner_id = ?1 ORDER BY t.owner_id IS NOT NULL, t.id",
        TARGET_COLS.split(", ").map(|c| format!("t.{c}")).collect::<Vec<_>>().join(", ")
    ))?;
    let rows = stmt.query_map([only_owner], |r| target_row(r, caller))?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().flatten().collect())
}

/// The destinations as read, with each kind named in the reader's language: the read itself runs where the request's
/// language is not known.
fn named(mut rows: Vec<Value>) -> Vec<Value> {
    for row in &mut rows {
        if let Some(c) = row["kind"].as_str().and_then(Channel::from_key) {
            row["label"] = c.title().into();
        }
    }
    rows
}

pub async fn list(State(app): State<App>, user: AuthUser) -> ApiResult {
    gate(&user)?;
    let (only, caller) = whose(&user);
    let targets = named(app.db.call(move |c| targets_json(c, only.as_deref(), &caller)).await?);
    let public_url = app.settings().public_url.clone();
    Ok(Json(json!({
        "targets": targets, "catalogue": catalogue(), "public_url": public_url,
        "can_add_server": user.admin_of_everyone(), "max_own": MAX_OWN_TARGETS,
    })))
}

// No `Debug`: it holds a secret on its way in.
#[derive(Deserialize)]
pub struct TargetBody {
    scope: Option<String>,
    kind: Option<String>,
    name: Option<String>,
    url: Option<String>,
    secret: Option<String>,
    topic: Option<String>,
    /// What this kind of destination needs beyond those: only mail has any.
    options: Option<BTreeMap<String, String>>,
    events: Option<Vec<String>>,
    with_addresses: Option<bool>,
    min_severity: Option<String>,
    accept_invalid_certs: Option<bool>,
    enabled: Option<bool>,
}

/// The destination a request describes: its fields where given, the stored ones otherwise, so that
/// changing which events a destination wants never means typing the address and the token again.
fn describe(body: TargetBody, stored: Option<&Target>, user: &AuthUser) -> std::result::Result<Target, FormError> {
    let bad = |m: String| FormError::from(ApiError::bad_request(m));
    let channel = match (stored, body.kind.as_deref()) {
        (Some(s), _) => s.channel, // a destination never changes its kind
        (None, Some(k)) => Channel::from_key(k).ok_or_else(|| bad(t("server.notify.unknown_kind", &[("kind", k.into())])))?,
        (None, None) => return Err(bad(t("server.notify.say_kind", &[]))),
    };
    let owner_id = match stored {
        Some(s) => s.owner_id.clone(),
        None => match body.scope.as_deref() {
            Some("server") | None if user.is_admin => None,
            Some("server") => return Err(ApiError::forbidden().into()),
            _ => Some(user.id.clone()),
        },
    };
    let name = match (body.name.as_deref().map(str::trim).filter(|n| !n.is_empty()), stored) {
        (Some(n), _) => n.chars().take(80).collect::<String>(),
        (None, Some(s)) => s.name.clone(),
        (None, None) => channel.title(),
    };
    // The name is written to the log: a line break in it would be a line of its own.
    if name.chars().any(char::is_control) {
        return Err(FormError::at("name", t("server.notify.too_long", &[("what", t("server.notify.name", &[]).into())])));
    }
    let url = match (body.url.as_deref().filter(|u| !u.trim().is_empty()), stored) {
        (Some(u), _) => clean_url(u, channel).map_err(|e| FormError::at("url", format!("{e}")))?,
        (None, Some(s)) => s.url.clone(),
        // A service FinStats already knows the address of is never asked for one.
        (None, None) => channel.fixed_url().map(str::to_string).ok_or_else(|| FormError::at("url", t("server.notify.enter_address_of", &[("channel", channel.title().into())])))?,
    };
    let secret = match (body.secret.filter(|s| !s.is_empty()), stored) {
        (Some(s), _) => s,
        // A stored token or password goes only where it was saved for: pointed at another server, it is typed again.
        (None, Some(s)) if !s.secret.is_empty() && !crate::services::same_place(&url, &s.url) => return Err(FormError::at("secret", t("server.notify.secret_again", &[]))),
        (None, Some(s)) => s.secret.clone(),
        (None, None) => String::new(),
    };
    if secret.len() > 512 || secret.chars().any(char::is_control) {
        return Err(FormError::at("secret", t("server.notify.not_a_token", &[])));
    }
    if secret.is_empty() && channel.secret_required() {
        let what = channel.secret_label().unwrap_or_else(|| t("server.notify.token", &[]));
        return Err(FormError::at("secret", t("server.notify.enter", &[("what", what.into())])));
    }
    let topic = match (body.topic.as_deref().filter(|t| !t.trim().is_empty()), stored) {
        _ if !channel.needs_topic() => None,
        (Some(t), _) => Some(clean_topic(channel, t).map_err(|e| FormError::at("topic", format!("{e}")))?),
        (None, Some(s)) => s.topic.clone(),
        (None, None) => return Err(FormError::at("topic", enter_topic(channel))),
    };
    // Only the fields this kind of destination asked for are kept: anything else a request carries is
    // not something FinStats would know what to do with, and is not stored.
    let given = body.options.unwrap_or_default();
    let mut options = BTreeMap::new();
    for extra in channel.extras() {
        let value = match (given.get(extra.key).map(|v| v.trim()).filter(|v| !v.is_empty()), stored) {
            (Some(v), _) => v.to_string(),
            (None, Some(s)) => s.option(extra.key).to_string(),
            (None, None) => String::new(),
        };
        let what = || extra.title().to_lowercase();
        if value.is_empty() {
            if extra.required {
                return Err(FormError::at(extra.key, t("server.notify.enter", &[("what", what().into())])));
            }
            continue;
        }
        if value.len() > 200 || value.chars().any(char::is_control) {
            return Err(FormError::at(extra.key, t("server.notify.too_long", &[("what", what().into())])));
        }
        if extra.address {
            crate::mail::address(&value).map_err(|e| FormError::at(extra.key, format!("{e}")))?;
        }
        options.insert(extra.key.to_string(), value);
    }
    let events = match (body.events, stored) {
        (Some(list), _) => {
            if let Some(bad_key) = list.iter().find(|k| Kind::from_key(k).is_none_or(|k| k.group().is_none())) {
                return Err(bad(t("server.notify.unknown_event", &[("event", bad_key.into())])));
            }
            list
        }
        (None, Some(s)) => s.events.clone(),
        (None, None) => Kind::default_events(),
    };
    let min_severity = match (body.min_severity.as_deref(), stored) {
        (Some(s), _) if SEVERITIES.contains(&s) => s.to_string(),
        (Some(s), _) => return Err(bad(t("server.notify.unknown_severity", &[("severity", s.into())]))),
        (None, Some(s)) => s.min_severity.clone(),
        (None, None) => INFO.to_string(),
    };
    let pick = |given: Option<bool>, was: Option<bool>, or: bool| given.or(was).unwrap_or(or);
    let with_addresses = pick(body.with_addresses, stored.map(|s| s.with_addresses), false);
    // Only an administrator may switch certificate checks off; a personal destination is public anyway.
    let accept_invalid_certs = user.is_admin && pick(body.accept_invalid_certs, stored.map(|s| s.accept_invalid_certs), false);
    // Somebody else's personal destination is theirs: an administrator may switch it off, choose what it is told or
    // remove it, never send it, its password and what it says, somewhere else, nor to whatever certificate answers.
    if let Some(s) = stored
        && s.owner_id.as_deref().is_some_and(|o| o != user.id)
        && (url != s.url || secret != s.secret || topic != s.topic || options != s.options || with_addresses != s.with_addresses
            || accept_invalid_certs != s.accept_invalid_certs)
    {
        return Err(ApiError::forbidden().into());
    }
    Ok(Target {
        id: stored.map(|s| s.id).unwrap_or(0),
        channel,
        name,
        url,
        secret,
        topic,
        options,
        owner_id,
        events,
        with_addresses,
        min_severity,
        accept_invalid_certs,
        enabled: pick(body.enabled, stored.map(|s| s.enabled), true),
        created_at: stored.map(|s| s.created_at).unwrap_or_else(db::now),
    })
}

fn stored_target(conn: &Connection, id: i64) -> Result<Option<Target>> {
    Ok(conn
        .query_row(&format!("SELECT {TARGET_COLS} FROM notify_targets WHERE id = ?1"), [id], read_target)
        .optional()?
        .flatten())
}

/// A destination belongs to the person who added it; an administrator may touch any of them.
fn may_touch(user: &AuthUser, t: &Target) -> bool {
    user.admin_of_everyone() || t.owner_id.as_deref() == Some(user.id.as_str())
}

/// The destination `id`, for somebody who may touch it: not found where there is none, forbidden where it is another's.
/// Whatever changes, removes or sends to one destination starts here.
async fn own_target(app: &App, user: &AuthUser, id: i64) -> std::result::Result<Target, ApiError> {
    let stored = app.db.call(move |c| stored_target(c, id)).await?.ok_or_else(|| ApiError::not_found("Destination"))?;
    if !may_touch(user, &stored) {
        return Err(ApiError::forbidden());
    }
    Ok(stored)
}

/// Whose destinations a caller is answered with, and who is asking: `only` their own, unless they administer everybody's.
fn whose(user: &AuthUser) -> (Option<String>, String) {
    ((!user.admin_of_everyone()).then(|| user.id.clone()), user.id.clone())
}

fn insert_target_in(c: &mut Connection, next: Target) -> Result<std::result::Result<i64, ApiError>> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (total, own): (i64, i64) = tx.query_row(
        "SELECT COUNT(*), COUNT(*) FILTER (WHERE owner_id IS ?1) FROM notify_targets",
        [&next.owner_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    if total as usize >= MAX_TARGETS {
        return Ok(Err(ApiError::bad_request(t("server.notify.max_targets", &[("count", MAX_TARGETS.into())]))));
    }
    if next.owner_id.is_some() && own as usize >= MAX_OWN_TARGETS {
        return Ok(Err(ApiError::bad_request(t("server.notify.max_own", &[("count", MAX_OWN_TARGETS.into())]))));
    }
    tx.execute(
        "INSERT INTO notify_targets(kind, name, url, secret, topic, owner_id, events, with_addresses, min_severity, accept_invalid_certs, enabled, created_at, options)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![next.channel.key(), next.name, next.url, next.secret, next.topic, next.owner_id,
            serde_json::to_string(&next.events)?, next.with_addresses, next.min_severity, next.accept_invalid_certs, next.enabled, next.created_at,
            serde_json::to_string(&next.options)?],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    tracing::info!("notification destination added: {} ({})", next.name, next.channel.label());
    Ok(Ok(id))
}

pub async fn create(State(app): State<App>, user: AuthUser, Json(body): Json<TargetBody>) -> FormResult {
    gate(&user)?;
    // A destination keeps sending after the key that made it is revoked: as with minting a key, only a session.
    crate::keys::only_a_session(&user)?;
    let next = describe(body, None, &user)?;
    if next.owner_id.is_some() {
        must_be_public(next.url()).await.map_err(|e| FormError::at("url", format!("{e}")))?;
    }
    let detail = target_detail(&next.name, next.channel, next.owner_id.is_some());
    let id = app.db.call(move |c| insert_target_in(c, next)).await??;
    reload(&app).await?;
    crate::audit::record(&app, crate::audit::Entry::new("target_added", crate::audit::Actor::from(&user)).target(id.to_string()).detail(detail));
    Ok(one(&app, &user, id).await?)
}

/// Write what an edit changed and nothing else: what it began from (`was`) may be seconds old, since a new address is looked
/// up first, and another edit may have been saved meanwhile. The address and what is sent there are one thing.
fn write_changes(conn: &Connection, id: i64, was: &Target, next: &Target) -> Result<()> {
    let set = |column: &str, value: &dyn crate::db::rusqlite::ToSql| conn.execute(&format!("UPDATE notify_targets SET {column} = ?2 WHERE id = ?1"), params![id, value]);
    if next.name != was.name {
        set("name", &next.name)?;
    }
    if next.events != was.events {
        set("events", &serde_json::to_string(&next.events)?)?;
    }
    if next.with_addresses != was.with_addresses {
        set("with_addresses", &next.with_addresses)?;
    }
    if next.min_severity != was.min_severity {
        set("min_severity", &next.min_severity)?;
    }
    if next.enabled != was.enabled {
        set("enabled", &next.enabled)?;
    }
    if next.url != was.url || next.secret != was.secret || next.topic != was.topic || next.options != was.options || next.accept_invalid_certs != was.accept_invalid_certs {
        conn.execute(
            "UPDATE notify_targets SET url = ?2, secret = ?3, topic = ?4, options = ?5, accept_invalid_certs = ?6 WHERE id = ?1",
            params![id, next.url, next.secret, next.topic, serde_json::to_string(&next.options)?, next.accept_invalid_certs],
        )?;
    }
    Ok(())
}

pub async fn update(State(app): State<App>, user: AuthUser, Path(id): Path<i64>, Json(body): Json<TargetBody>) -> FormResult {
    gate(&user)?;
    crate::keys::only_a_session(&user)?;
    let stored = own_target(&app, &user, id).await?;
    let next = describe(body, Some(&stored), &user)?;
    if next.owner_id.is_some() && next.url != stored.url {
        must_be_public(next.url()).await.map_err(|e| FormError::at("url", format!("{e}")))?;
    }
    let detail = target_detail(&stored.name, stored.channel, stored.owner_id.is_some());
    app.db.call(move |c| whole(c, || write_changes(c, id, &stored, &next))).await?;
    reload(&app).await?;
    crate::audit::record(&app, crate::audit::Entry::new("target_changed", crate::audit::Actor::from(&user)).target(id.to_string()).detail(detail));
    Ok(one(&app, &user, id).await?)
}

/// Name, channel and whose it is, never the address, which is the credential.
fn target_detail(name: &str, channel: Channel, own: bool) -> Value {
    json!({ "name": name, "channel": channel.key(), "owner": if own { "own" } else { "server" } })
}

pub async fn remove(State(app): State<App>, user: AuthUser, Path(id): Path<i64>) -> ApiResult {
    gate(&user)?;
    // As making or changing one: a destination removed with a key stays removed after the key is revoked.
    crate::keys::only_a_session(&user)?;
    let stored = own_target(&app, &user, id).await?;
    app.db.call(move |c| Ok(c.execute("DELETE FROM notify_targets WHERE id = ?1", [id])?)).await?;
    crate::audit::record(&app, crate::audit::Entry::new("target_removed", crate::audit::Actor::from(&user)).target(id.to_string()).detail(target_detail(&stored.name, stored.channel, stored.owner_id.is_some())));
    reload(&app).await?;
    Ok(Json(json!({ "ok": true })))
}

/// The Test button: one message to one destination, now, and the answer is what the other side said.
/// It goes down the same path as everything else, so a test that arrives proves the real thing works.
/// Whether a person has sent all the tests a minute may send one destination. A test goes out at once, outside the queue,
/// so it keeps to a minute of its own, as long as everything else's; kept by who sends it, since a destination removed
/// and added again is another id.
fn test_too_soon(user_id: &str, now: i64) -> bool {
    static SENT: std::sync::OnceLock<std::sync::Mutex<HashMap<String, (i64, usize)>>> = std::sync::OnceLock::new();
    over_the_minute(&mut SENT.get_or_init(Default::default).lock().unwrap(), user_id.to_string(), now)
}

pub async fn test(State(app): State<App>, user: AuthUser, Path(id): Path<i64>) -> ApiResult {
    gate(&user)?;
    let stored = own_target(&app, &user, id).await?;
    if test_too_soon(&user.id, db::now()) {
        return Err(ApiError::new(axum::http::StatusCode::TOO_MANY_REQUESTS, t("server.api.too_soon", &[])));
    }
    let event = test_event(&user.name, &stored.name);
    let msg = message(&event, stored.with_addresses, Some(&app.settings().public_url));
    let stored = Arc::new(stored);
    let outcome = send_apart(&app, &stored, msg).await;
    let now = db::now();
    let (ok, error) = match &outcome {
        Ok(()) => (true, None),
        Err(e) => (false, Some(e.message.clone())),
    };
    let error_for_db = error.clone();
    app.db.call(move |c| note_target(c, id, now, error_for_db.as_deref())).await?;
    Ok(Json(json!({ "ok": ok, "error": error })))
}

async fn one(app: &App, user: &AuthUser, id: i64) -> ApiResult {
    let (only, caller) = whose(user);
    let list = named(app.db.call(move |c| targets_json(c, only.as_deref(), &caller)).await?);
    let found = list.into_iter().find(|t| t["id"].as_i64() == Some(id)).ok_or_else(|| ApiError::not_found("Destination"))?;
    Ok(Json(json!({ "target": found })))
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    limit: Option<usize>,
}

/// What has been sent lately, and how it went. Somebody who only has destinations of their own sees only
/// what went to them; the events themselves are already on the pages they belong to.
pub async fn history(State(app): State<App>, user: AuthUser, Query(q): Query<HistoryQuery>) -> ApiResult {
    gate(&user)?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let (only, caller) = whose(&user);
    let rows = app.db.call(move |c| recent_rows(c, only.as_deref(), &caller, limit)).await?;
    let mut events = fold_recent(rows, limit);
    // Read where the request's language is not known: each kind is named here, in the reader's.
    for e in &mut events {
        if let Some(kind) = e["kind"].as_str().and_then(Kind::from_key) {
            e["label"] = kind.label().into();
        }
    }
    Ok(Json(json!({ "events": events })))
}

/// What was raised lately, one row per delivery. `only`: just what went to this person's own destinations. Whatever
/// is only ever somebody's own (a watchlist) is left out unless it is `caller`'s, administrators included.
fn recent_rows(c: &Connection, only: Option<&str>, caller: &str, limit: usize) -> Result<Vec<Value>> {
    let private: Vec<&str> = Kind::ALL.into_iter().filter(|k| k.need() == Need::Owner).map(Kind::key).collect();
    let mut stmt = c.prepare(
        "SELECT e.id, e.kind, e.severity, e.at, e.user_name, e.title, e.body, e.historic,
                d.target_id, t.name, t.kind, d.state, d.attempts, d.sent_at, d.error
         FROM notify_events e
         LEFT JOIN notify_deliveries d ON d.event_id = e.id
         LEFT JOIN notify_targets t ON t.id = d.target_id
         WHERE (?1 IS NULL OR t.owner_id = ?1) AND (e.kind NOT IN (SELECT value FROM json_each(?3)) OR e.user_id = ?4)
         ORDER BY e.at DESC, e.id DESC, d.target_id LIMIT ?2",
    )?;
    let rows: Vec<Value> = stmt
        // One row per delivery, and an event has at most one for every destination there can be.
        .query_map(params![only, (limit * MAX_TARGETS) as i64, serde_json::to_string(&private)?, caller], |r| {
            let kind: String = r.get(1)?;
            let target: Option<i64> = r.get(8)?;
            Ok(json!({
                "id": r.get::<_, i64>(0)?, "kind": kind, "label": Kind::from_key(&kind).map(Kind::label),
                "severity": r.get::<_, String>(2)?, "at": r.get::<_, i64>(3)?, "user_name": r.get::<_, Option<String>>(4)?,
                "title": r.get::<_, String>(5)?, "body": r.get::<_, String>(6)?, "historic": r.get::<_, bool>(7)?,
                "delivery": target.map(|id| json!({ "target_id": id, "target": r.get::<_, Option<String>>(9).ok(),
                    "channel": r.get::<_, Option<String>>(10).ok(), "state": r.get::<_, Option<String>>(11).ok(),
                    "attempts": r.get::<_, Option<i64>>(12).ok(), "sent_at": r.get::<_, Option<i64>>(13).ok(),
                    "error": r.get::<_, Option<String>>(14).ok() })),
            }))
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// One entry per event, with every delivery of it underneath, at most `limit` events.
fn fold_recent(rows: Vec<Value>, limit: usize) -> Vec<Value> {
    let mut events: Vec<Value> = vec![];
    for row in rows {
        let id = row["id"].clone();
        let delivery = row["delivery"].clone();
        let full = events.len() >= limit;
        match events.last_mut().filter(|e| e["id"] == id) {
            Some(existing) => {
                if let (Some(list), false) = (existing["deliveries"].as_array_mut(), delivery.is_null()) {
                    list.push(delivery);
                }
            }
            None if full => break, // the next event would be one too many
            None => {
                let mut event = row.clone();
                let map = event.as_object_mut().expect("built as an object");
                map.remove("delivery");
                map.insert("deliveries".into(), if delivery.is_null() { json!([]) } else { json!([delivery]) });
                events.push(event);
            }
        }
    }
    events
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::db::rusqlite::Connection;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for m in crate::db::MIGRATIONS {
            c.execute_batch(m).unwrap();
        }
        c.execute_batch(
            "INSERT INTO users(id, name, is_admin, updated_at) VALUES ('ua', 'alice', 1, 1), ('ub', 'bob', 0, 1), ('uc', 'carol', 0, 1);
             INSERT INTO user_permissions(user_id, permissions, updated_at) VALUES ('ub', '[\"sign_in\",\"notify\"]', 1), ('uc', '[\"sign_in\",\"notify\",\"see_everyone\",\"see_network\",\"see_server\"]', 1);",
        )
        .unwrap();
        c
    }

    #[test]
    fn concurrent_creates_obey_the_cap() {
        for (owner, limit) in [(Some("ub"), MAX_OWN_TARGETS), (None, MAX_TARGETS)] {
            let dir = std::env::temp_dir().join(format!("finstats-cap-notify-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
            std::fs::create_dir_all(&dir).unwrap();
            let db = db::Db::open(&dir.join("finstats.db")).unwrap();
            db.conn().unwrap().execute("INSERT INTO users(id, name, updated_at) VALUES ('ub', 'bob', 1)", []).unwrap();
            for _ in 0..limit - 1 { assert!(insert_target_in(&mut db.conn().unwrap(), target(0, owner, &[])).unwrap().is_ok()); }
            let connections: Vec<_> = (0..6).map(|_| db.conn().unwrap()).collect();
            drop(connections);
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(64));
            let threads: Vec<_> = (0..64).map(|_| {
                let db = db.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    insert_target_in(&mut db.conn().unwrap(), target(0, owner, &[])).unwrap().is_ok()
                })
            }).collect();
            let made = threads.into_iter().map(|t| usize::from(t.join().unwrap())).sum::<usize>();
            assert_eq!(made, 1);
            let count: i64 = db.conn().unwrap().query_row("SELECT COUNT(*) FROM notify_targets", [], |r| r.get(0)).unwrap();
            assert_eq!(count, limit as i64);
            drop(db);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn capped_destination_insert_refuses_at_both_limits() {
        let mut c = conn();
        for _ in 0..MAX_OWN_TARGETS {
            assert!(insert_target_in(&mut c, target(0, Some("ub"), &[])).unwrap().is_ok());
        }
        assert!(insert_target_in(&mut c, target(0, Some("ub"), &[])).unwrap().is_err());
        for _ in MAX_OWN_TARGETS..MAX_TARGETS {
            assert!(insert_target_in(&mut c, target(0, None, &[])).unwrap().is_ok());
        }
        assert!(insert_target_in(&mut c, target(0, None, &[])).unwrap().is_err());
        assert_eq!(c.query_row("SELECT COUNT(*) FROM notify_targets", [], |r| r.get::<_, i64>(0)).unwrap(), MAX_TARGETS as i64);
    }

    /// The last event on the list keeps every destination it went to, like the others.
    #[test]
    fn the_last_event_listed_keeps_all_its_deliveries() {
        let row = |id: i64, target: i64| json!({ "id": id, "title": "t", "delivery": { "target_id": target } });
        let events = fold_recent(vec![row(9, 1), row(9, 2), row(8, 1), row(8, 2), row(8, 3), row(7, 1)], 2);
        let deliveries: Vec<usize> = events.iter().map(|e| e["deliveries"].as_array().unwrap().len()).collect();
        assert_eq!(deliveries, [2, 3]);
    }

    /// The history is read one row per delivery, and an event has as many as there are destinations that wanted it: read
    /// as four rows an event, six destinations left 34 of the 50 events asked for, the last without all its deliveries.
    #[test]
    fn the_history_holds_as_many_events_as_asked_for_however_many_destinations() {
        let c = conn();
        let f = bus(&c, (1..=6).map(|id| target(id, None, &[Kind::NewItems])).collect());
        for n in 0..60 {
            assert!(raise_in(&c, &f, &Event::new(Kind::NewItems, format!("notify:new_items:x:{n}"), "New in the library: Big Buck Bunny", "Big Buck Bunny")).unwrap());
        }
        let events = fold_recent(recent_rows(&c, None, "ua", 50).unwrap(), 50);
        let deliveries: Vec<usize> = events.iter().map(|e| e["deliveries"].as_array().unwrap().len()).collect();
        assert_eq!(deliveries, vec![6; 50]);
    }

    pub(crate) fn target(id: i64, owner: Option<&str>, events: &[Kind]) -> Target {
        Target {
            id,
            channel: Channel::Webhook,
            name: format!("Destination {id}"),
            url: "https://example.com/hook".into(),
            secret: "s3cret-token".into(),
            topic: None,
            options: BTreeMap::new(),
            owner_id: owner.map(str::to_string),
            events: events.iter().map(|k| k.key().to_string()).collect(),
            with_addresses: false,
            min_severity: INFO.into(),
            accept_invalid_certs: false,
            enabled: true,
            created_at: 0,
        }
    }

    fn stored(kind: Kind) -> Stored {
        Stored {
            id: 1,
            kind,
            severity: kind.severity().into(),
            at: 1_000,
            user_id: None,
            user_name: Some("alice".into()),
            title: "Impossible travel: alice".into(),
            body: "Oslo, Norway and London, United Kingdom, 1160 km apart, 40 minutes apart.".into(),
            link: Some("/security".into()),
            data: vec![("Person".into(), "alice".into()), ("From".into(), "Oslo, Norway, signed in".into())],
            private: vec![("From address".into(), "203.0.113.9".into()), ("To address".into(), "198.51.100.4".into())],
        }
    }

    /// Anything that looks like an address, wherever it ended up in the message.
    fn names_an_address(text: &str) -> bool {
        text.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == ':'))
            .any(|word| crate::network::canonical(word).is_some())
    }

    #[test]
    fn no_address_leaves_a_destination_that_did_not_ask_for_one() {
        for kind in Kind::ALL {
            let e = stored(kind);
            let m = message(&e, false, Some("https://finstats.example"));
            let all = format!("{} {} {}", m.title, m.text(), m.fields.iter().map(|(a, b)| format!("{a} {b}")).collect::<Vec<_>>().join(" "));
            assert!(!names_an_address(&all), "{}: an address reached a destination that did not ask for one: {all}", kind.key());
            assert_eq!(m.fields.len(), 2, "{}: only the public fields", kind.key());
        }
        let m = message(&stored(Kind::Travel), true, Some("https://finstats.example"));
        assert!(names_an_address(&m.text()), "with the switch on, the addresses are the point");
        assert_eq!(m.link.as_deref(), Some("https://finstats.example/security"));
        assert_eq!(message(&stored(Kind::Travel), true, Some("")).link, None, "no address for FinStats, no link");
    }

    #[test]
    fn a_link_lands_on_the_settings_section_that_holds_the_thing() {
        // Settings is one section on screen at a time, so a link to bare `/settings` lands on the first one
        // and leaves the reader to find the failed job, the backup or the connection themselves.
        assert_eq!(task_failed_event("sync_users", "timed out").link.as_deref(), Some("/settings/system"));
        assert_eq!(backup_failed_event("disk full").link.as_deref(), Some("/settings/backups"));
        assert_eq!(service_state_event("Sonarr", "calendar", Some("connection refused"), 1).link.as_deref(), Some("/settings/connections"));
        assert_eq!(service_state_event("Sonarr", "calendar", None, 2).link.as_deref(), Some("/settings/connections"));
        assert_eq!(test_event("alice", "Living room").link.as_deref(), Some("/settings/notifications"));
    }

    #[test]
    fn a_personal_destination_carries_exactly_what_its_owner_may_see() {
        let own = Some("ub");
        let plain = Perms::from_keys(["sign_in", "notify"]);
        let everyone = Perms::from_keys(["sign_in", "notify", "see_everyone"]);
        let network = Perms::from_keys(["sign_in", "notify", "see_everyone", "see_network"]);
        let server = Perms::from_keys(["sign_in", "notify", "see_server"]);
        let all = Kind::tickable().collect::<Vec<_>>();
        let t = target(1, own, &all);
        let may = |kind: Kind, about: Option<&str>, perms: Perms| wanted_by(&t, kind, kind.severity(), 10, about, Some(perms));

        assert!(may(Kind::PlayStarted, Some("ub"), plain), "their own play, always");
        assert!(!may(Kind::PlayStarted, Some("uc"), plain), "somebody else's play needs see_everyone");
        assert!(may(Kind::PlayStarted, Some("uc"), everyone));
        assert!(may(Kind::Travel, Some("ub"), plain), "an alert about yourself is yours");
        assert!(!may(Kind::Travel, Some("uc"), everyone), "somebody else's places need see_network as well");
        assert!(may(Kind::Travel, Some("uc"), network));
        assert!(!may(Kind::FailedSignIns, Some("uc"), network), "somebody else's failed sign-ins need see_server too, as on the Security page");
        assert!(may(Kind::FailedSignIns, Some("uc"), Perms::from_keys(["sign_in", "notify", "see_everyone", "see_network", "see_server"])));
        assert!(may(Kind::FailedSignIns, Some("ub"), plain), "attempts on your own account are yours");
        assert!(!may(Kind::TaskFailed, None, everyone), "the server's business needs see_server");
        // A job's or a connection's failure says what the pages say only to who may run jobs: a person's name and the
        // size of their history, Sonarr's or Seerr's internal address.
        for k in [Kind::TaskFailed, Kind::BackupFailed, Kind::ServiceDown, Kind::ServiceBack] {
            assert!(!may(k, None, server), "{} with see_server alone", k.key());
            assert!(may(k, None, Perms::from_keys(["sign_in", "notify", "see_server", "manage"])));
        }
        assert!(may(Kind::NewItems, None, plain), "wanted by anybody; which titles they may see is `owner_sees_title`'s to decide");
        assert!(!wanted_by(&t, Kind::NewItems, INFO, 10, None, None), "somebody who may not sign in is told nothing");
        // "Be sent notifications" taken away: their destinations go quiet, which they could no longer do themselves.
        assert!(!may(Kind::PlayStarted, Some("ub"), Perms::from_keys(["sign_in", "see_everyone"])), "sent notifications without being allowed them");

        let server_own = target(2, None, &all);
        assert!(wanted_by(&server_own, Kind::Travel, ALERT, 10, Some("uc"), None), "the server's own destination is not filtered");
    }

    /// A failed job is announced by what it is called for somebody who never reads the log, never by its id.
    #[test]
    fn every_task_has_a_name_for_its_failure_notice() {
        for id in crate::state::TASK_IDS {
            assert_ne!(task_label(id), id, "`{id}` would be announced by its id");
        }
    }

    /// A watchlist is its owner's alone (2.1): no permission, however broad, and no destination of the server's is
    /// told what somebody put on theirs.
    #[test]
    fn a_watchlist_arrival_is_told_to_its_owner_alone() {
        let all = Kind::tickable().collect::<Vec<_>>();
        let k = Kind::WatchlistAvailable;
        let mine = target(1, Some("ub"), &all);
        assert!(wanted_by(&mine, k, k.severity(), 10, Some("ub"), Some(Perms::from_keys(["sign_in", "notify"]))), "their own, with nothing granted but being sent notifications");
        assert!(!wanted_by(&mine, k, k.severity(), 10, Some("uc"), Some(Perms::ALL)), "somebody else's, not even to an administrator");
        assert!(!wanted_by(&target(2, None, &all), k, k.severity(), 10, Some("ub"), None), "nor to a destination of the server's");
        assert!(Kind::tickable().any(|x| x == k));
        assert!(!Kind::default_events().contains(&k.key().to_string()), "off until its owner ticks it");
    }

    #[test]
    fn the_catalogue_says_which_kinds_only_ever_go_to_one_s_own_destinations() {
        let own: Vec<String> = catalogue()["events"].as_array().unwrap().iter().filter(|e| e["own_only"] == json!(true)).map(|e| e["key"].as_str().unwrap().to_string()).collect();
        assert_eq!(own, ["watchlist_available"], "the page offers these only to a destination of one's own, and ticks none of them by itself");
    }

    #[test]
    fn an_administrator_s_history_leaves_out_what_was_somebody_s_own_watchlist() {
        let c = conn();
        bus(&c, vec![target(1, Some("ub"), &[Kind::WatchlistAvailable, Kind::NewItems]), target(2, None, &[Kind::NewItems])]);
        c.execute_batch(
            "INSERT INTO notify_events(id, kind, severity, at, created_at, dedupe, user_id, user_name, title, body, data, private, historic) VALUES
               (1, 'watchlist_available', 'info', 5, 5, 'w1', 'ub', 'bob', 'Now on the server: Sintel', 'x', '[]', '[]', 0),
               (2, 'new_items', 'info', 6, 6, 'n1', NULL, NULL, 'New: Big Buck Bunny', 'x', '[]', '[]', 0);
             INSERT INTO notify_deliveries(event_id, target_id, state, attempts, next_at) VALUES (1, 1, 'sent', 1, 0), (2, 2, 'sent', 1, 0);",
        )
        .unwrap();
        let kinds = |only: Option<&str>, caller: &str| -> Vec<String> {
            recent_rows(&c, only, caller, 50).unwrap().iter().map(|r| r["kind"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(kinds(None, "ua"), ["new_items"], "an administrator sees every event but somebody else's watchlist");
        assert_eq!(kinds(Some("ub"), "ub"), ["watchlist_available"], "its owner sees their own");
        assert_eq!(kinds(None, "ub"), ["new_items", "watchlist_available"], "an administrator's own is theirs to see");
    }

    /// "Include addresses" is the owner's wish, not a permission: an address reaches a personal destination
    /// only when its owner may see addresses in FinStats itself.
    #[test]
    fn a_personal_destination_is_sent_addresses_only_with_see_network() {
        let everyone = Perms::from_keys(["sign_in", "notify", "see_everyone"]);
        let network = Perms::from_keys(["sign_in", "notify", "see_everyone", "see_network"]);
        let mut t = target(1, Some("ub"), &[Kind::PlayStarted]);
        t.with_addresses = true;
        let mut play = stored(Kind::PlayStarted);
        play.user_id = Some("ua".into());
        assert_eq!(deliverable(&t, &play, Some(everyone)), Some(false), "no see_network, no address");
        assert_eq!(deliverable(&t, &play, Some(network)), Some(true));
        play.user_id = Some("ub".into());
        assert_eq!(deliverable(&t, &play, Some(Perms::from_keys(["sign_in", "notify"]))), Some(false), "not even one's own: FinStats does not show it");
        let mut server = target(2, None, &[Kind::PlayStarted]);
        server.with_addresses = true;
        assert_eq!(deliverable(&server, &play, None), Some(true), "the server's own destination is the administrators' choice");
    }

    /// A queued delivery waits up to an hour between tries: switching a destination off, or taking away
    /// what let its owner see the thing, must reach what is still waiting.
    #[test]
    fn what_is_still_queued_is_asked_again_before_it_is_sent() {
        let mut play = stored(Kind::PlayStarted);
        play.user_id = Some("ua".into());
        let t = target(1, Some("ub"), &[Kind::PlayStarted]);
        assert_eq!(deliverable(&t, &play, Some(Perms::from_keys(["sign_in", "notify", "see_everyone"]))), Some(false));
        assert_eq!(deliverable(&t, &play, Some(Perms::from_keys(["sign_in", "notify"]))), None, "see_everyone taken away");
        assert_eq!(deliverable(&t, &play, Some(Perms::from_keys(["sign_in", "see_everyone"]))), None, "being sent notifications taken away");
        let mut off = target(2, None, &[Kind::PlayStarted]);
        off.enabled = false;
        assert_eq!(deliverable(&off, &play, None), None, "switched off");
    }

    #[test]
    fn a_destination_hears_only_what_it_asked_for() {
        let t = target(1, None, &[Kind::NewItems]);
        assert!(wanted_by(&t, Kind::NewItems, INFO, 10, None, None));
        assert!(!wanted_by(&t, Kind::PlayStarted, INFO, 10, Some("ua"), None), "an unticked kind is never sent");

        let mut loud = target(2, None, &[Kind::NewItems, Kind::Travel]);
        loud.min_severity = WARN.into();
        assert!(!wanted_by(&loud, Kind::NewItems, INFO, 10, None, None), "below the severity it asked for");
        assert!(wanted_by(&loud, Kind::Travel, ALERT, 10, Some("ua"), None));

        let mut off = target(3, None, &[Kind::NewItems]);
        off.enabled = false;
        assert!(!wanted_by(&off, Kind::NewItems, INFO, 10, None, None));

        let mut fresh = target(4, None, &[Kind::NewItems]);
        fresh.created_at = 5_000;
        assert!(!wanted_by(&fresh, Kind::NewItems, INFO, 4_999, None, None), "nothing that happened before it existed");
        assert!(wanted_by(&fresh, Kind::NewItems, INFO, 5_000, None, None));
    }

    /// The destinations as they really are: rows in the database, which is what a delivery points at.
    pub(crate) fn bus(c: &Connection, targets: Vec<Target>) -> Fanout {
        for t in &targets {
            c.execute(
                "INSERT INTO notify_targets(id, kind, name, url, secret, topic, owner_id, events, min_severity, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![t.id, t.channel.key(), t.name, t.url, t.secret, t.topic, t.owner_id, serde_json::to_string(&t.events).unwrap(), t.min_severity, t.created_at],
            )
            .unwrap();
        }
        Fanout::build(c, Arc::new(targets.into_iter().map(Arc::new).collect()), &Settings::default()).unwrap()
    }

    /// What is due at one destination goes out in the order of `SEVERITIES`, the last of them first, and the oldest first
    /// among equals. A severity this version does not know counts as the least, as it does everywhere else.
    #[test]
    fn what_is_due_goes_out_the_most_severe_first_and_the_oldest_first_among_equals() {
        let c = conn();
        let f = bus(&c, vec![target(1, None, &[Kind::NewItems])]);
        for (n, severity) in [INFO, WARN, ALERT, "loud", WARN].into_iter().enumerate() {
            assert!(raise_in(&c, &f, &Event::new(Kind::NewItems, format!("notify:new_items:x:{n}"), format!("{n}"), "Big Buck Bunny").severity(severity)).unwrap());
        }
        c.execute("UPDATE notify_deliveries SET next_at = 0", []).unwrap();
        let mut order = vec![];
        while let Some(next) = due(&c, db::now(), &[]).unwrap().into_iter().next() {
            order.push((next.event.severity.clone(), next.event.title.clone()));
            record(&c, next.event.id, 1, 1, Ok(())).unwrap();
        }
        let expected = [(ALERT, "2"), (WARN, "1"), (WARN, "4"), (INFO, "0"), ("loud", "3")].map(|(s, t)| (s.to_string(), t.to_string()));
        assert_eq!(order, expected);
    }

    /// A destination sends a few a minute, so what goes first matters: a flood of warnings queued first kept a real alert
    /// waiting behind them for as long as the flood lasted.
    #[test]
    fn an_alert_is_sent_before_the_warnings_queued_ahead_of_it() {
        let c = conn();
        let f = bus(&c, vec![target(1, None, &[Kind::FailedSignIns, Kind::NewCountry])]);
        for n in 0..3 {
            raise_in(&c, &f, &Event::new(Kind::FailedSignIns, format!("notify:signins:x:{n}"), "5 failed sign-ins", "5 attempts.").severity(WARN)).unwrap();
        }
        raise_in(&c, &f, &Event::new(Kind::NewCountry, "notify:country:x", "A sign-in from a new country", "Somewhere new.").severity(ALERT)).unwrap();
        c.execute("UPDATE notify_deliveries SET next_at = 0", []).unwrap();
        assert_eq!(due(&c, db::now(), &[]).unwrap()[0].event.severity, ALERT);
    }

    /// Written whole or not at all, and never begun as a read: work that looks before it writes, outside a transaction of its
    /// caller's, failed at once when another write came between the two, and what it was about was told to nobody.
    #[test]
    fn what_is_written_whole_takes_its_turn_to_write_from_the_start() {
        let dir = std::env::temp_dir().join(format!("finstats-whole-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
        let open = || {
            let c = Connection::open(&path).unwrap();
            c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 0; CREATE TABLE IF NOT EXISTS t(n)").unwrap();
            c
        };
        let (ours, theirs) = (open(), open());
        whole(&ours, || {
            let n: i64 = ours.query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))?;
            assert!(theirs.execute("INSERT INTO t VALUES (9)", []).is_err(), "another write came in between");
            ours.execute("INSERT INTO t VALUES (?1)", [n])?;
            Ok(())
        })
        .unwrap();
        // Inside a caller's transaction it is a part of that one, and undone alone.
        ours.execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES (1)").unwrap();
        assert!(whole(&ours, || { ours.execute("INSERT INTO t VALUES (2)", [])?; anyhow::bail!("no") as Result<()> }).is_err());
        ours.execute_batch("COMMIT").unwrap();
        assert!(whole(&ours, || { ours.execute("INSERT INTO t VALUES (3)", [])?; anyhow::bail!("no") as Result<()> }).is_err());
        assert!(ours.is_autocommit());
        assert_eq!(ours.query_row("SELECT group_concat(n) FROM t", [], |r| r.get::<_, String>(0)).unwrap(), "0,1");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// After a step back to an older FinStats, the queue may hold kinds it has no word for: twenty of them were all a pass
    /// ever read, and everything else waited behind them.
    #[test]
    fn a_kind_from_a_newer_finstats_is_left_alone_and_blocks_nobody() {
        let c = conn();
        let f = bus(&c, vec![target(1, None, &[Kind::NewItems])]);
        for n in 0..30 {
            raise_in(&c, &f, &Event::new(Kind::NewItems, format!("later:{n}"), "From later", "Unknown here.").severity(ALERT)).unwrap();
        }
        c.execute("UPDATE notify_events SET kind = 'from_a_later_version'", []).unwrap();
        assert_eq!(next_due_at(&c, &[]).unwrap(), None, "nothing to wake up for");
        raise_in(&c, &f, &Event::new(Kind::NewItems, "new:1", "Sintel", "Added to the library.")).unwrap();
        let next = due(&c, db::now(), &[]).unwrap();
        assert_eq!(next.iter().map(|d| d.event.title.as_str()).collect::<Vec<_>>(), ["Sintel"]);
        assert!(due(&c, db::now(), &[1]).unwrap().is_empty(), "busy with one already");
        assert_eq!(c.query_row("SELECT COUNT(*) FROM notify_deliveries", [], |r| r.get::<_, i64>(0)).unwrap(), 31, "and they stay for the version that knows them");
    }

    /// A destination removed a moment ago may still be in memory. Queueing for it failed, and with it everybody after it on
    /// the list, for an event that was already written down and so was never raised again: the message was lost.
    #[test]
    fn a_destination_that_is_gone_does_not_keep_the_next_one_from_being_told() {
        let c = conn();
        c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
        let f = bus(&c, vec![target(1, None, &[Kind::Travel]), target(2, None, &[Kind::Travel])]);
        c.execute("DELETE FROM notify_targets WHERE id = 1", []).unwrap();
        assert!(raise_in(&c, &f, &Event::new(Kind::Travel, "alert", "Impossible travel: alice", "Oslo and London.")).unwrap());
        let told: Vec<i64> = c.prepare("SELECT target_id FROM notify_deliveries").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(told, [2]);
    }

    /// Written down and queued, or neither: an event whose queueing failed was known from then on and never sent.
    #[test]
    fn an_event_that_could_not_be_queued_is_raised_again() {
        let c = conn();
        let f = bus(&c, vec![target(1, None, &[Kind::Travel])]);
        let alert = || Event::new(Kind::Travel, "alert", "Impossible travel: alice", "Oslo and London.");
        c.execute_batch("CREATE TRIGGER full BEFORE INSERT ON notify_deliveries BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END").unwrap();
        assert!(raise_in(&c, &f, &alert()).is_err());
        c.execute_batch("DROP TRIGGER full").unwrap();
        assert!(raise_in(&c, &f, &alert()).unwrap(), "the next pass finds it again, and it is still news");
        assert_eq!(c.query_row("SELECT COUNT(*) FROM notify_deliveries", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }

    /// Saving a new address looks its name up first; the destination was switched off meanwhile, and the slower edit put
    /// back everything it had read before that.
    #[test]
    fn a_slow_edit_writes_only_what_it_changed() {
        let c = conn();
        bus(&c, vec![target(1, None, &[Kind::NewItems])]);
        let was = stored_target(&c, 1).unwrap().unwrap();
        let edited = |change: &dyn Fn(&mut Target)| {
            let mut t = stored_target(&c, 1).unwrap().unwrap();
            t.enabled = true;
            t.name = was.name.clone();
            change(&mut t);
            t
        };
        let (slow, quick) = (edited(&|t| t.url = "https://example.com/new".into()), edited(&|t| t.enabled = false));
        write_changes(&c, 1, &was, &quick).unwrap();
        write_changes(&c, 1, &was, &slow).unwrap();
        let now = stored_target(&c, 1).unwrap().unwrap();
        assert_eq!((now.url.as_str(), now.enabled, now.secret.as_str()), ("https://example.com/new", false, "s3cret-token"));
        write_changes(&c, 1, &was, &edited(&|t| (t.events, t.name, t.with_addresses, t.min_severity) = (vec!["travel".into()], "Phone".into(), true, WARN.into()))).unwrap();
        let now = stored_target(&c, 1).unwrap().unwrap();
        assert_eq!((now.url.as_str(), now.enabled, now.events, now.name, now.with_addresses, now.min_severity), ("https://example.com/new", false, vec!["travel".into()], "Phone".into(), true, WARN.into()));
    }

    /// An outage is told once an hour at most, and the last word about a service is always how it is: one that stops again
    /// within the hour is told when the hour is over, if it still does not answer.
    #[test]
    fn an_outage_is_told_at_most_once_an_hour_and_the_last_word_is_true() {
        let t = 100_000;
        let told = |down: bool, at: i64, last_down: Option<i64>| Some(Told { down, at, last_down });
        assert_eq!(say(None, true, t), Say::Now, "nothing was said yet");
        assert_eq!(say(None, false, t), Say::Now, "for somebody who hears only of the good news");
        assert_eq!(say(told(true, t - 60, Some(t - 60)), false, t), Say::Now, "back, whenever it is");
        assert_eq!(say(told(false, t - 60, Some(t - 120)), true, t), Say::At(t - 120 + 3_600), "again within the hour: held");
        assert_eq!(say(told(false, t - 60, Some(t - 3_600)), true, t), Say::Now);
        assert_eq!(say(told(true, t - 60, Some(t - 60)), true, t), Say::Nothing, "said already");
        assert_eq!(say(told(true, t - 90_000, Some(t - 90_000)), true, t), Say::Now, "another outage, its end never seen");
        assert_eq!(say(told(false, t - 60, Some(t - 120)), false, t), Say::Nothing, "back before anybody was told it was gone again");
        assert_eq!(say(told(false, t + 90_000, Some(t + 80_000)), true, t), Say::At(t + 3_600), "a clock that was set back holds it an hour, not a day");
    }

    #[tokio::test]
    async fn a_service_that_stops_again_within_the_hour_is_told_when_the_hour_is_over() {
        let app = crate::state::test_app();
        app.db.call(|c| Ok(c.execute("INSERT INTO notify_targets(id, kind, name, url, secret, events, min_severity, created_at) VALUES (1, 'webhook', 'Hook', 'https://example.com', '', '[\"service_down\",\"service_back\"]', 'info', 0)", [])?)).await.unwrap();
        reload(&app).await.unwrap();
        let said = || app.db.call(|c| Ok(c.prepare("SELECT kind FROM notify_events ORDER BY id")?.query_map([], |r| r.get::<_, String>(0))?.collect::<std::result::Result<Vec<_>, _>>()?));
        for down in [Some("502"), None, Some("502"), None, Some("502")] {
            service_state(&app, "Sonarr", "Sonarr", down).await;
        }
        assert_eq!(said().await.unwrap(), ["service_down", "service_back"], "one pair an hour");
        assert!(outages_held(&app).await.is_some(), "the third outage waits for the hour");
        assert_eq!(said().await.unwrap().len(), 2, "which is not over");
        app.db.call(|c| Ok(c.execute("UPDATE notify_events SET at = at - 3600", [])?)).await.unwrap();
        assert!(outages_held(&app).await.is_none());
        assert_eq!(said().await.unwrap(), ["service_down", "service_back", "service_down"], "still down: that is the last word");
        // One that went quiet again and was then taken away in Settings is nobody's news.
        service_state(&app, "Sonarr", "Sonarr", None).await;
        service_state(&app, "Sonarr", "Sonarr", Some("502")).await;
        forget_service(&app, "Sonarr");
        app.db.call(|c| Ok(c.execute("UPDATE notify_events SET at = at - 3600", [])?)).await.unwrap();
        assert!(outages_held(&app).await.is_none());
        assert_eq!(said().await.unwrap().len(), 4);
    }

    /// A connection that is removed is nobody's news any more: what was held about it went out when its hour was over, as
    /// "Sonarr is not answering" about a Sonarr that was no longer there, and its state stayed for the life of the process.
    #[tokio::test]
    async fn removing_a_connection_forgets_what_was_held_about_it() {
        let app = crate::state::test_app();
        app.db
            .call(|c| {
                c.execute("INSERT INTO notify_targets(id, kind, name, url, secret, events, min_severity, created_at) VALUES (1, 'webhook', 'Hook', 'https://example.com', '', '[\"service_down\",\"service_back\"]', 'info', 0)", [])?;
                Ok(c.execute("INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (1, 'sonarr', 'Sonarr', 'http://nas:8989', 'k', 1)", [])?)
            })
            .await
            .unwrap();
        reload(&app).await.unwrap();
        crate::services::reload(&app).await.unwrap();
        for down in [Some("502"), None, Some("502")] {
            service_state(&app, "Sonarr", "Sonarr", down).await;
        }
        assert!(outages_held(&app).await.is_some(), "the second outage waits for the hour");
        assert!(crate::services::remove(State(app.clone()), crate::auth::JellyfinAdmin(admin()), Path(1)).await.is_ok());
        assert!(app.outages.lock().unwrap().is_empty(), "nothing is remembered about a connection that is gone");
        app.db.call(|c| Ok(c.execute("UPDATE notify_events SET at = at - 3600", [])?)).await.unwrap();
        assert!(outages_held(&app).await.is_none());
        let said: i64 = app.db.call(|c| Ok(c.query_row("SELECT COUNT(*) FROM notify_events", [], |r| r.get(0))?)).await.unwrap();
        assert_eq!(said, 2, "and nothing more is said about it");
    }

    /// What was said is in the history, so whoever watches a service can ask it after a restart: Jellyfin told to be down,
    /// FinStats restarted, and nobody remembered there was an "answering again" owed.
    #[tokio::test]
    async fn an_outage_told_before_a_restart_is_ended_after_it() {
        let app = crate::state::test_app();
        app.db.call(|c| Ok(c.execute("INSERT INTO notify_targets(id, kind, name, url, secret, events, min_severity, created_at) VALUES (1, 'webhook', 'Hook', 'https://example.com', '', '[\"service_down\",\"service_back\"]', 'info', 0)", [])?)).await.unwrap();
        reload(&app).await.unwrap();
        assert!(!told_down(&app, "Jellyfin").await, "nothing was ever said");
        service_state(&app, "Jellyfin", "the server everything comes from", Some("connection refused")).await;
        // The restart: what is in memory is gone, the history is not.
        app.outages.lock().unwrap().clear();
        assert!(told_down(&app, "Jellyfin").await, "the last word was that it does not answer");
        assert!(!told_down(&app, "Sonarr").await, "about that one, and no other");
        service_state(&app, "Jellyfin", "the server everything comes from", None).await;
        let said = app.db.call(|c| Ok(c.prepare("SELECT kind FROM notify_events ORDER BY id")?.query_map([], |r| r.get::<_, String>(0))?.collect::<std::result::Result<Vec<_>, _>>()?)).await.unwrap();
        assert_eq!(said, ["service_down", "service_back"]);
        assert!(!told_down(&app, "Jellyfin").await, "and now the last word is that it does");
    }

    /// `say` decides how often a service is spoken of, so the key must never be what drops a notice: two "answering
    /// again" in one moment, and the last word about the service was that it does not answer.
    #[test]
    fn two_notices_about_one_service_in_one_moment_are_two() {
        let c = conn();
        let f = bus(&c, vec![target(1, None, &[Kind::ServiceDown, Kind::ServiceBack])]);
        for nth in 0..50 {
            assert!(raise_service_state(&c, &f, "Sonarr", "Sonarr", Some("502")).unwrap(), "not answering, notice {nth}");
            assert!(raise_service_state(&c, &f, "Sonarr", "Sonarr", None).unwrap(), "answering again, notice {nth}");
        }
        let told = told_of(&c, "Sonarr").unwrap().unwrap();
        assert!(!told.down, "the last word is the last notice");
    }

    /// The sender asks about what is held on every pass, so asking must not wake it: it would never sleep while
    /// anything was held, an hour at the longest. It is woken when something was raised, or the state changed.
    #[tokio::test]
    async fn a_held_outage_lets_the_sender_sleep() {
        let app = crate::state::test_app();
        let woken = || futures_util::FutureExt::now_or_never(app.notify_wake.notified()).is_some();
        service_state(&app, "Radarr", "Radarr", Some("502")).await;
        assert!(!woken(), "no destination yet: nobody to tell, and the sender is left asleep");
        app.db.call(|c| Ok(c.execute("INSERT INTO notify_targets(id, kind, name, url, secret, events, min_severity, created_at) VALUES (1, 'webhook', 'Hook', 'https://example.com', '', '[\"service_down\",\"service_back\"]', 'info', 0)", [])?)).await.unwrap();
        reload(&app).await.unwrap();
        for down in [Some("502"), None, Some("502")] {
            service_state(&app, "Sonarr", "Sonarr", down).await;
            assert!(woken(), "a change is the sender's to hear of: something to send, or a new moment to wake at");
        }
        assert!(outages_held(&app).await.is_some(), "the second outage waits for the hour");
        assert!(!woken(), "nothing was raised, so the sender sleeps until the hour is over");
        app.db.call(|c| Ok(c.execute("UPDATE notify_events SET at = at - 3600", [])?)).await.unwrap();
        assert!(outages_held(&app).await.is_none());
        assert!(woken(), "what was held is raised now, and has to be sent");
    }

    /// Two edits at once: each reads the destinations and then puts them in memory, and the older reading could land last
    /// and stay, so a destination that was removed was held until a restart. One waits for the other, and reads after it.
    #[tokio::test]
    async fn the_destinations_are_read_after_whoever_is_already_reading_them() {
        let app = crate::state::test_app();
        let first = LOADING.lock().await;
        let second = tokio::spawn({
            let app = app.clone();
            async move { reload(&app).await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        app.db.call(|c| Ok(c.execute("INSERT INTO notify_targets(id, kind, name, url, secret, events, min_severity, created_at) VALUES (1, 'webhook', 'Hook', 'https://example.com', '', '[]', 'info', 0)", [])?)).await.unwrap();
        drop(first);
        second.await.unwrap().unwrap();
        assert_eq!(all(&app).len(), 1);
    }

    #[test]
    fn an_event_is_written_once_and_queued_once_per_destination() {
        let c = conn();
        let f = bus(&c, vec![target(1, None, &[Kind::NewItems]), target(2, None, &[Kind::PlayStarted])]);
        let event = || Event::new(Kind::NewItems, "notify:new_items:x:1", "New in the library: Big Buck Bunny", "Big Buck Bunny");

        assert!(raise_in(&c, &f, &event()).unwrap(), "the first time is news");
        assert!(!raise_in(&c, &f, &event()).unwrap(), "deriving the same thing again is not");
        let events: i64 = c.query_row("SELECT COUNT(*) FROM notify_events", [], |r| r.get(0)).unwrap();
        let queued: i64 = c.query_row("SELECT COUNT(*) FROM notify_deliveries WHERE state = 'queued'", [], |r| r.get(0)).unwrap();
        assert_eq!((events, queued), (1, 1), "one event, and only the destination that asked for it");
    }

    #[test]
    fn nothing_is_written_down_that_nothing_is_listening_for() {
        let c = conn();
        let f = bus(&c, vec![target(1, None, &[Kind::NewItems])]);
        let play = Event::new(Kind::PlayStarted, "notify:play:start:7", "alice started watching", "Big Buck Bunny").about("ua", "alice");
        assert!(!raise_in(&c, &f, &play).unwrap(), "an install where nobody asked for plays must not write a row for every one");
        eq_rows(&c, 0);
        // The same event, once somebody is listening for it.
        let f = bus(&c, vec![target(2, None, &[Kind::PlayStarted])]);
        assert!(raise_in(&c, &f, &play).unwrap());
        eq_rows(&c, 1);
    }

    /// A session stops working the moment Jellyfin disables or deletes somebody; their destinations must
    /// stop with it, or an administrator removed from Jellyfin goes on being sent everything, addresses included.
    #[test]
    fn a_destination_of_somebody_disabled_or_removed_in_jellyfin_is_told_nothing() {
        for gone in ["is_disabled", "removed"] {
            let c = conn();
            c.execute(&format!("UPDATE users SET {gone} = 1 WHERE id = 'ua'"), []).unwrap();
            let f = bus(&c, vec![target(1, Some("ua"), &[Kind::PlayStarted])]);
            let play = Event::new(Kind::PlayStarted, "notify:play:start:7", "bob started watching", "Big Buck Bunny").about("ub", "bob");
            raise_in(&c, &f, &play).unwrap();
            let queued: i64 = c.query_row("SELECT COUNT(*) FROM notify_deliveries", [], |r| r.get(0)).unwrap();
            assert_eq!(queued, 0, "an administrator whose account is {gone} was still told");
        }
    }

    /// FinStats follows Jellyfin: somebody kept out of a library, or with a title hidden from them, is not told on their
    /// own destination that it arrived. The server's destinations are the administrators' and stay as they are.
    #[test]
    fn a_personal_destination_is_not_told_of_a_title_its_owner_may_not_see() {
        let c = conn();
        c.execute_batch(
            "INSERT INTO items(id, library_id, type, name, removed, updated_at) VALUES ('bbb', 'films', 'Movie', 'Big Buck Bunny', 0, 0), ('late', 'adult', 'Movie', 'Elephants Dream', 0, 0);
             UPDATE users SET access_all = 0, access_libraries = '[\"films\"]' WHERE id = 'ub';",
        )
        .unwrap();
        let f = bus(&c, vec![target(1, Some("ub"), &[Kind::NewItems]), target(2, None, &[Kind::NewItems])]);
        let arrived = |id: &str| Event::new(Kind::NewItems, format!("notify:new_items:{id}:1"), "New in the library", "A title").link(format!("/items/{id}"));
        raise_in(&c, &f, &arrived("late")).unwrap();
        raise_in(&c, &f, &arrived("bbb")).unwrap();
        let told: Vec<(i64, String)> = c
            .prepare("SELECT d.target_id, e.link FROM notify_deliveries d JOIN notify_events e ON e.id = d.event_id ORDER BY d.target_id, e.link")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(told, [(1, "/items/bbb".to_string()), (2, "/items/bbb".to_string()), (2, "/items/late".to_string())]);
    }

    fn eq_rows(c: &Connection, want: i64) {
        let n: i64 = c.query_row("SELECT COUNT(*) FROM notify_events", [], |r| r.get(0)).unwrap();
        assert_eq!(n, want, "{want} event row(s) expected");
    }

    #[test]
    fn something_found_long_afterwards_is_recorded_and_nobody_is_told() {
        let c = conn();
        let f = bus(&c, vec![target(1, None, &[Kind::RequestAvailable])]);
        let old = Event::new(Kind::RequestAvailable, "notify:request:1:5", "Ready to watch: Winterline", "It is here")
            .at(db::now() - HISTORIC_S - 60);
        assert!(raise_in(&c, &f, &old).unwrap());
        let historic: bool = c.query_row("SELECT historic FROM notify_events", [], |r| r.get(0)).unwrap();
        let queued: i64 = c.query_row("SELECT COUNT(*) FROM notify_deliveries", [], |r| r.get(0)).unwrap();
        assert!(historic && queued == 0, "history is written down, not announced");
    }

    #[test]
    fn a_destination_that_will_not_take_it_is_given_up_on_rather_than_tried_for_ever() {
        let waits: Vec<Option<i64>> = (1..=5).map(backoff).collect();
        assert_eq!(waits, vec![Some(30), Some(120), Some(600), Some(3_600), None]);
        assert!(waits.iter().flatten().sum::<i64>() > 4_000, "long enough for anything that is coming back");
    }

    /// Retry-After says when to come back, not whether to: a proxy that answers 503 with it for good must
    /// be given up on after the same five tries as anything else, not retried for the thirty days kept.
    #[test]
    fn a_destination_that_always_asks_for_later_is_still_given_up_on() {
        let c = conn();
        let f = bus(&c, vec![target(1, None, &[Kind::NewItems])]);
        raise_in(&c, &f, &Event::new(Kind::NewItems, "notify:new_items:x:1", "New in the library: Big Buck Bunny", "Big Buck Bunny")).unwrap();
        let event_id: i64 = c.query_row("SELECT id FROM notify_events", [], |r| r.get(0)).unwrap();
        record(&c, event_id, 1, 2, Err(("503".into(), Some(60)))).unwrap();
        let (state, wait): (String, i64) = c.query_row("SELECT state, next_at - ?1 FROM notify_deliveries", [db::now()], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(state, "queued");
        assert!((59..=61).contains(&wait), "the delay it asked for is kept: {wait}");
        record(&c, event_id, 1, 5, Err(("503".into(), Some(60)))).unwrap();
        let state: String = c.query_row("SELECT state FROM notify_deliveries", [], |r| r.get(0)).unwrap();
        assert_eq!(state, "failed");
    }

    /// The card shows how each destination's last message went: when one last got through, and what went wrong since.
    #[test]
    fn a_destination_says_when_it_last_took_a_message_and_what_went_wrong_since() {
        let c = conn();
        let f = bus(&c, vec![target(1, None, &[Kind::NewItems])]);
        raise_in(&c, &f, &Event::new(Kind::NewItems, "notify:new_items:x:1", "New in the library: Big Buck Bunny", "Big Buck Bunny")).unwrap();
        let event_id: i64 = c.query_row("SELECT id FROM notify_events", [], |r| r.get(0)).unwrap();
        let health = || c.query_row("SELECT last_ok_at, last_error FROM notify_targets", [], |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<String>>(1)?))).unwrap();
        assert_eq!(health(), (None, None));
        record(&c, event_id, 1, 1, Err(("502 from hooks.example.com".into(), None))).unwrap();
        assert_eq!(health(), (None, Some("502 from hooks.example.com".into())));
        record(&c, event_id, 1, 2, Ok(())).unwrap();
        let (ok_at, error) = health();
        assert!(ok_at.is_some_and(|at| (db::now() - at).abs() <= 2) && error.is_none(), "taken, and nothing wrong any more: {ok_at:?} {error:?}");
        record(&c, event_id, 1, 3, Err(("timed out".into(), None))).unwrap();
        assert_eq!(health(), (ok_at, Some("timed out".into())), "when it last worked is kept beside what went wrong after");
    }

    /// A destination that takes a connection and never answers held the one sender for its whole timeout, five tries
    /// each, and everybody else's notifications waited behind it. Destinations are sent to side by side, so a quick one
    /// is not held up by a dead one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_destination_that_never_answers_holds_up_nobody_else() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let tarpit = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let quick = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (slow_at, quick_at) = (tarpit.local_addr().unwrap(), quick.local_addr().unwrap());
        tokio::spawn(async move {
            let mut held = vec![];
            while let Ok((s, _)) = tarpit.accept().await {
                held.push(s); // taken, and never answered
            }
        });
        tokio::spawn(async move {
            while let Ok((mut s, _)) = quick.accept().await {
                let mut buf = vec![0; 65_536];
                let _ = s.read(&mut buf).await;
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
            }
        });
        let app = crate::state::test_app();
        app.db
            .call(move |c| {
                for (id, at) in [(1, slow_at), (2, quick_at)] {
                    c.execute(
                        "INSERT INTO notify_targets(id, kind, name, url, secret, events, min_severity, created_at) VALUES (?1, 'webhook', ?2, ?3, '', '[\"new_items\"]', 'info', 0)",
                        params![id, format!("Destination {id}"), format!("http://{at}/hook")],
                    )?;
                }
                Ok(())
            })
            .await
            .unwrap();
        reload(&app).await.unwrap();
        let bus_app = app.clone();
        app.db
            .call(move |c| {
                let bus = Fanout::of(c, &bus_app)?;
                for n in 0..3 {
                    raise_in(c, &bus, &Event::new(Kind::NewItems, format!("new:{n}"), "Sintel", "Added to the library."))?;
                }
                Ok(())
            })
            .await
            .unwrap();
        let started = std::time::Instant::now();
        let sender = app.clone();
        tokio::spawn(async move { drain(&sender, &mut Default::default()).await });
        // An order, not a time: all three are sent while the first to the dead one is still on its way. Waited for in
        // turn, the dead one's first try is over (and counted) before the quick one has had all of its own.
        loop {
            let (sent, tried) = sent_and_tried(&app).await;
            if sent == 3 {
                assert_eq!(tried, 0, "the quick destination waited behind the one that never answers");
                break;
            }
            assert!(started.elapsed() < PATIENCE, "the quick destination was never sent to ({sent} of 3 sent)");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// How long a test waits for something that must happen, on a machine that is doing a lot else. Never what a test is
    /// about: what is asserted is an order.
    const PATIENCE: Duration = Duration::from_secs(30);

    /// In one reading: how many messages destination 2 has been sent, and how many tries destination 1 has behind it.
    async fn sent_and_tried(app: &App) -> (i64, i64) {
        app.db
            .call(|c| {
                Ok(c.query_row(
                    "SELECT (SELECT COUNT(*) FROM notify_deliveries WHERE target_id = 2 AND state = 'sent'), (SELECT COALESCE(MAX(attempts), 0) FROM notify_deliveries WHERE target_id = 1)",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .await
            .unwrap()
    }

    /// A webhook that answers every message with `status` after `wait`, and how many it has been sent.
    async fn webhook(status: &'static str, wait: Duration) -> (std::net::SocketAddr, Arc<std::sync::atomic::AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (at, got) = (listener.local_addr().unwrap(), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
        let counted = got.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let counted = counted.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0; 65_536];
                    let _ = s.read(&mut buf).await;
                    counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    tokio::time::sleep(wait).await;
                    let _ = s.write_all(format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").as_bytes()).await;
                });
            }
        });
        (at, got)
    }

    /// An app with these webhooks (id, address, what it wants), in memory as in the database.
    async fn app_with(hooks: Vec<(i64, std::net::SocketAddr, &'static str)>) -> App {
        let app = crate::state::test_app();
        app.db
            .call(move |c| {
                for (id, at, events) in hooks {
                    c.execute(
                        "INSERT INTO notify_targets(id, kind, name, url, secret, events, min_severity, created_at) VALUES (?1, 'webhook', ?2, ?3, '', ?4, 'info', 0)",
                        params![id, format!("Destination {id}"), format!("http://{at}/hook"), events],
                    )?;
                }
                Ok(())
            })
            .await
            .unwrap();
        reload(&app).await.unwrap();
        app
    }

    /// How a delivery to `target` of the event `dedupe` stands, or "" when there is none.
    async fn state_of(app: &App, dedupe: &'static str, target: i64) -> String {
        app.db
            .call(move |c| {
                Ok(c.query_row("SELECT d.state FROM notify_deliveries d JOIN notify_events e ON e.id = d.event_id WHERE e.dedupe = ?1 AND d.target_id = ?2", params![dedupe, target], |r| r.get(0))
                    .optional()?
                    .unwrap_or_default())
            })
            .await
            .unwrap()
    }

    /// One that answers slowly, and inside its time, is no timeout: the batch it was in was waited for to its end, so one
    /// person's slow mail server held up everybody's messages for minutes, alerts included. Nobody waits for another's.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_destination_that_answers_slowly_holds_up_no_alert() {
        // Slow, and inside `SEND_TIMEOUT`: the longer it takes, the longer the alert has to get past it on a busy machine.
        let (slow, slow_got) = webhook("500 Internal Server Error", Duration::from_secs(4)).await;
        let (quick, _) = webhook("200 OK", Duration::ZERO).await;
        let app = app_with(vec![(1, slow, "[\"new_items\"]"), (2, quick, "[\"travel\"]")]).await;
        for n in 0..10 {
            raise(&app, Event::new(Kind::NewItems, format!("new:{n}"), "Sintel", "Added to the library.")).await;
        }
        let sender = app.clone();
        tokio::spawn(async move { drain(&sender, &mut Default::default()).await });
        let started = std::time::Instant::now();
        while slow_got.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            assert!(started.elapsed() < PATIENCE, "the slow destination was never sent to");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // The slow one has its first, and has not answered it. An order, not a time: the alert is sent before it does.
        raise(&app, Event::new(Kind::Travel, "alert", "Impossible travel: alice", "Oslo and London.")).await;
        loop {
            let (sent, tried) = sent_and_tried(&app).await;
            if sent == 1 {
                assert_eq!(tried, 0, "the alert waited behind another destination");
                break;
            }
            assert!(started.elapsed() < PATIENCE, "the alert was never sent");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// An alert for the very destination that is busy goes out next, not after everything that was already in its batch.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_alert_goes_next_at_a_destination_with_a_backlog() {
        let (hook, got) = webhook("200 OK", Duration::from_millis(300)).await;
        let app = app_with(vec![(1, hook, "[\"new_items\",\"travel\"]")]).await;
        for n in 0..10 {
            raise(&app, Event::new(Kind::NewItems, format!("new:{n}"), "Sintel", "Added to the library.")).await;
        }
        let sender = app.clone();
        tokio::spawn(async move { drain(&sender, &mut Default::default()).await });
        while got.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        raise(&app, Event::new(Kind::Travel, "alert", "Impossible travel: alice", "Oslo and London.")).await;
        while state_of(&app, "alert", 1).await != "sent" {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let before = got.load(std::sync::atomic::Ordering::SeqCst);
        assert!(before <= 4, "{} messages went out before the alert", before - 1);
    }

    /// On a full disk a message went out and that it did could not be written down, so it was due again at once: the same
    /// message twenty times a minute, for as long as the disk was full, with the sender never at rest. It is sent once,
    /// and written down when there is room.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_message_that_could_not_be_written_down_as_sent_is_not_sent_again() {
        let (hook, got) = webhook("200 OK", Duration::ZERO).await;
        let app = app_with(vec![(1, hook, "[\"new_items\"]")]).await;
        raise(&app, Event::new(Kind::NewItems, "new:1", "Sintel", "Added to the library.")).await;
        let full = "CREATE TRIGGER full BEFORE UPDATE ON notify_deliveries BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END";
        app.db.call(move |c| Ok(c.execute_batch(full)?)).await.unwrap();
        let mut sending = Sending::default();
        let rested = tokio::time::timeout(Duration::from_secs(5), drain(&app, &mut sending)).await;
        assert_eq!(got.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(rested.is_ok(), "the sender went round and round");

        app.db.call(|c| Ok(c.execute_batch("DROP TRIGGER full")?)).await.unwrap();
        sending.held.clear(); // a moment later
        drain(&app, &mut sending).await;
        assert_eq!((state_of(&app, "new:1", 1).await.as_str(), got.load(std::sync::atomic::Ordering::SeqCst)), ("sent", 1));
    }

    /// The sender is one task for every destination, started once. A destination whose far end makes sending panic (a mail
    /// server of somebody's own choosing found a way, through the mail library) once ended that task for good, and nobody
    /// was told anything again, security alerts included. Such a send is a failed delivery; everybody else is still sent to.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_send_that_panics_fails_its_delivery_and_the_sender_goes_on() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let hostile = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let quick = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (hostile_at, quick_at) = (hostile.local_addr().unwrap(), quick.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = hostile.accept().await {
                tokio::spawn(async move {
                    let _ = s.write_all(b"220 mail.invalid\r\n").await;
                    let mut buf = [0u8; 512];
                    let _ = s.read(&mut buf).await;
                    let _ = s.write_all(b"250-mail.invalid\r\n250  \r\n").await;
                    let _ = s.read(&mut buf).await;
                });
            }
        });
        tokio::spawn(async move {
            while let Ok((mut s, _)) = quick.accept().await {
                let mut buf = vec![0; 65_536];
                let _ = s.read(&mut buf).await;
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
            }
        });
        let app = crate::state::test_app();
        app.db
            .call(move |c| {
                c.execute(
                    "INSERT INTO notify_targets(id, kind, name, url, secret, topic, events, min_severity, created_at, options)
                     VALUES (1, 'email', 'Mail', ?1, '', 'alice@example.com', '[\"new_items\"]', 'info', 0, '{\"from\":\"finstats@example.com\"}')",
                    [format!("smtp://{hostile_at}")],
                )?;
                c.execute(
                    "INSERT INTO notify_targets(id, kind, name, url, secret, events, min_severity, created_at) VALUES (2, 'webhook', 'Hook', ?1, '', '[\"new_items\"]', 'info', 0)",
                    [format!("http://{quick_at}/hook")],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        reload(&app).await.unwrap();
        let bus_app = app.clone();
        app.db
            .call(move |c| {
                let bus = Fanout::of(c, &bus_app)?;
                raise_in(c, &bus, &Event::new(Kind::NewItems, "new:1".to_string(), "Sintel", "Added to the library."))?;
                Ok(())
            })
            .await
            .unwrap();
        let sender = app.clone();
        let drained = tokio::spawn(async move { drain(&sender, &mut Default::default()).await });
        let ended = tokio::time::timeout(Duration::from_secs(30), drained).await.expect("the sender was still busy after 30 s");
        assert!(ended.is_ok(), "the sender panicked: {ended:?}");
        let (hook, mail): (String, String) = app
            .db
            .call(|c| {
                let state = |t: i64| c.query_row("SELECT state FROM notify_deliveries WHERE target_id = ?1", [t], |r| r.get::<_, String>(0));
                Ok((state(2)?, state(1)?))
            })
            .await
            .unwrap();
        assert_eq!(hook, "sent", "the other destination was still sent to");
        assert_ne!(mail, "sent", "the panicking send is not counted as sent");
    }

    #[test]
    fn a_destination_that_times_out_again_and_again_is_left_alone_for_a_while() {
        let mut s = Sending::default();
        assert!(!s.timed_out(1, true, 100) && !s.timed_out(1, true, 100));
        assert!(!s.timed_out(1, false, 100), "an answer in between starts the count again");
        assert!(!s.timed_out(1, true, 100) && !s.timed_out(1, true, 100));
        assert!(s.timed_out(1, true, 100), "the third in a row");
        assert_eq!(s.paused_until(1, 101), Some(100 + PAUSE_S));
        assert_eq!(s.paused_until(2, 101), None, "another destination is not touched");
        assert_eq!(s.paused_until(1, 100 + PAUSE_S), None, "and then it is tried again");
    }

    #[test]
    fn a_busy_evening_cannot_rate_limit_a_destination_into_silence() {
        let mut used = HashMap::new();
        let now = 1_000_000;
        for n in 0..PER_MINUTE {
            assert!(!over_the_minute(&mut used, 1, now), "message {n} of the minute goes out");
        }
        assert!(over_the_minute(&mut used, 1, now), "the next one waits");
        assert!(!over_the_minute(&mut used, 2, now), "another destination has its own minute");
        assert!(!over_the_minute(&mut used, 1, now + 60), "and the next minute starts again");
    }

    #[test]
    fn what_the_page_is_told_about_a_destination_never_includes_its_address_or_its_token() {
        let c = conn();
        c.execute(
            "INSERT INTO notify_targets(id, kind, name, url, secret, topic, owner_id, events, min_severity, created_at)
             VALUES (7, 'discord', 'Household', 'https://discord.com/api/webhooks/123/s3cret-token', 'tok3n', NULL, NULL, '[\"new_items\"]', 'info', 1)",
            [],
        )
        .unwrap();
        let rows = targets_json(&c, None, "ua").unwrap();
        let text = serde_json::to_string(&rows).unwrap();
        assert!(!text.contains("s3cret-token") && !text.contains("tok3n"), "a webhook URL is itself a credential: {text}");
        assert!(text.contains("discord.com"), "the host is shown, so the owner knows which one this is");
        assert_eq!(rows[0]["has_secret"], true);
        assert_eq!(rows[0]["scope"], "server");
        assert!(targets_json(&c, Some("ub"), "ub").unwrap().is_empty(), "somebody else's destination is not theirs to see");
        // A personal destination says whose it is, so an administrator's list can tell "yours" from bob's.
        c.execute("UPDATE notify_targets SET owner_id = 'ub'", []).unwrap();
        let rows = targets_json(&c, None, "ua").unwrap();
        assert_eq!((rows[0]["scope"].as_str(), rows[0]["owner_id"].as_str(), rows[0]["owner_name"].as_str()), (Some("me"), Some("ub"), Some("bob")));
    }

    /// A destination as an API request describes one.
    fn body(value: Value) -> TargetBody {
        serde_json::from_value(value).expect("a destination body")
    }

    fn admin() -> AuthUser {
        AuthUser { id: "ua".into(), name: "alice".into(), is_admin: true, perms: Perms::ALL, credential: Default::default(), ip: None }
    }

    /// A stored token or password goes only where it was saved for, and somebody else's personal destination is theirs:
    /// an administrator may switch it off or remove it, not point it, and the mail password with it, at another server.
    #[tokio::test]
    async fn a_stored_secret_is_not_sent_to_a_new_address_and_anothers_destination_is_not_moved() {
        let mut stored = test_target(Channel::Gotify, "https://gotify.example.com");
        let mine = describe(body(json!({ "url": "https://attacker.example" })), Some(&stored), &admin()).err().expect("the stored token went to a new address");
        assert_eq!(mine.field, Some("secret"));
        assert!(describe(body(json!({ "url": "https://attacker.example", "secret": "new-token" })), Some(&stored), &admin()).is_ok());
        stored.owner_id = Some("ub".into());
        assert!(describe(body(json!({ "url": "https://attacker.example", "secret": "new-token" })), Some(&stored), &admin()).is_err(), "an administrator moved somebody else's destination");
        assert!(describe(body(json!({ "enabled": false })), Some(&stored), &admin()).is_ok(), "an administrator may switch it off");
    }

    /// Switching certificate checks off on somebody else's destination sends their token, or their mailbox password, to
    /// whatever certificate answers: it is theirs, as the address and the secret are.
    #[tokio::test]
    async fn an_administrator_does_not_switch_certificate_checks_off_on_somebody_else_s_destination() {
        let mut stored = test_target(Channel::Gotify, "https://gotify.example.com");
        stored.owner_id = Some("ub".into());
        assert!(describe(body(json!({ "accept_invalid_certs": true })), Some(&stored), &admin()).is_err(), "certificate checks switched off on bob's destination");
        assert!(describe(body(json!({ "accept_invalid_certs": false, "enabled": false })), Some(&stored), &admin()).is_ok(), "unchanged, it may still be switched off");
    }

    /// A destination's name is written to the log when it is added and when it will not take a message: a line break in
    /// it would write a line of its own.
    #[test]
    fn a_destination_s_name_holds_no_control_characters() {
        let refused = describe(body(json!({ "kind": "webhook", "url": "https://hooks.example.com/x", "name": "Household\nINFO forged" })), None, &admin()).err().expect("a name with a line break");
        assert_eq!(refused.field, Some("name"));
        assert!(describe(body(json!({ "kind": "webhook", "url": "https://hooks.example.com/x", "name": "Household" })), None, &admin()).is_ok());
    }

    /// An ntfy topic without a token is the whole credential on ntfy.sh, and a Pushover user key half of one: somebody
    /// else's are not shown, an administrator's list included, and the line that names it masks the topic.
    #[test]
    fn somebody_else_s_topic_is_not_shown_even_to_an_administrator() {
        let c = conn();
        c.execute(
            "INSERT INTO notify_targets(id, kind, name, url, secret, topic, owner_id, events, min_severity, created_at) VALUES
             (1, 'ntfy', 'Mine', 'https://ntfy.sh', '', 'sam-private-topic-8f3k2', 'ub', '[]', 'info', 1),
             (2, 'pushover', 'Phone', 'https://api.pushover.net', 'app-token', 'uQiRzpo4DXghDmr9QzzfQu27cmVRsG', 'ub', '[]', 'info', 1)",
            [],
        )
        .unwrap();
        let text = serde_json::to_string(&targets_json(&c, None, "ua").unwrap()).unwrap();
        assert!(!text.contains("sam-private-topic-8f3k2") && !text.contains("uQiRzpo4DXghDmr9QzzfQu27cmVRsG"), "{text}");
        let own = targets_json(&c, None, "ub").unwrap();
        assert_eq!(own[0]["topic"], "sam-private-topic-8f3k2", "the owner reads their own");
        assert_eq!(own[1]["topic"], "uQiRzpo4DXghDmr9QzzfQu27cmVRsG");
    }

    /// A destination keeps sending after the key that made it is revoked, so a key may not make or change one: a leaked
    /// key that could would have left a way of being told everything behind it, as minting a successor would.
    #[tokio::test]
    async fn a_key_does_not_make_or_change_a_destination() {
        let app = crate::state::test_app();
        let mut by_key = admin();
        by_key.credential = crate::auth::Credential::Key { id: 1, grant: crate::grants::KeyGrant::everything() };
        let made = create(State(app.clone()), by_key.clone(), Json(body(json!({ "kind": "webhook", "url": "https://hooks.example.com/x" })))).await;
        assert_eq!(made.err().map(|e| e.error.0), Some(axum::http::StatusCode::FORBIDDEN));
        let changed = update(State(app), by_key, Path(1), Json(body(json!({ "enabled": false })))).await;
        assert_eq!(changed.err().map(|e| e.error.0), Some(axum::http::StatusCode::FORBIDDEN));
    }

    /// An administrator reads and tests everybody's destinations, and through a key for their own data only their own.
    #[tokio::test]
    async fn an_administrators_key_for_their_own_data_reaches_their_own_destinations_alone() {
        let app = crate::state::test_app();
        app.db
            .call(|c| {
                Ok(c.execute_batch(
                    "INSERT INTO users(id, name, is_admin, updated_at) VALUES ('ua', 'alice', 1, 1), ('ub', 'bob', 0, 1);
                     INSERT INTO notify_targets(id, name, kind, url, owner_id, created_at) VALUES (1, 'Household', 'webhook', 'https://hooks.example.com/x', NULL, 1),
                       (2, 'Mine', 'ntfy', 'https://ntfy.sh', 'ua', 1), (3, 'Phone', 'ntfy', 'https://ntfy.sh', 'ub', 1);",
                )?)
            })
            .await
            .unwrap();
        let own = AuthUser { perms: Perms { see_everyone: false, ..Perms::ALL }, credential: crate::auth::Credential::Key { id: 1, grant: crate::grants::KeyGrant::everything() }, ..admin() };
        let ids = async |u: AuthUser| list(State(app.clone()), u).await.unwrap().0["targets"].as_array().unwrap().iter().map(|t| t["id"].as_i64().unwrap()).collect::<Vec<_>>();
        assert_eq!((ids(admin()).await, ids(own.clone()).await), (vec![1, 2, 3], vec![2]));
        assert_eq!(test(State(app.clone()), own, Path(3)).await.err().map(|e| e.0), Some(axum::http::StatusCode::FORBIDDEN));
    }

    /// Changing, removing and testing a destination ask the same thing first: one that is not there is not found, and one
    /// that is another's (or the household's) is not to be touched by somebody who is no administrator.
    #[tokio::test]
    async fn anothers_destination_is_not_changed_removed_or_tested_and_one_that_is_not_there_is_not_found() {
        use axum::http::StatusCode;
        let app = crate::state::test_app();
        app.db
            .call(|c| {
                Ok(c.execute_batch(
                    "INSERT INTO users(id, name, is_admin, updated_at) VALUES ('ua', 'alice', 1, 1), ('ub', 'bob', 0, 1);
                     INSERT INTO notify_targets(id, name, kind, url, owner_id, created_at) VALUES (1, 'Household', 'webhook', 'https://hooks.example.com/x', NULL, 1),
                       (2, 'Hers', 'ntfy', 'https://ntfy.sh', 'ua', 1), (3, 'Phone', 'ntfy', 'https://ntfy.sh', 'ub', 1);",
                )?)
            })
            .await
            .unwrap();
        let bob = || AuthUser { id: "ub".into(), name: "bob".into(), is_admin: false, perms: Perms::from_keys(["sign_in", "notify"]), ..admin() };
        let off = || Json(body(json!({ "enabled": false })));
        for (id, refusal) in [(1, StatusCode::FORBIDDEN), (2, StatusCode::FORBIDDEN), (99, StatusCode::NOT_FOUND)] {
            assert_eq!(update(State(app.clone()), bob(), Path(id), off()).await.err().map(|e| e.error.0), Some(refusal), "changing {id}");
            assert_eq!(remove(State(app.clone()), bob(), Path(id)).await.err().map(|e| e.0), Some(refusal), "removing {id}");
            assert_eq!(test(State(app.clone()), bob(), Path(id)).await.err().map(|e| e.0), Some(refusal), "testing {id}");
        }
        let ids = async |u: AuthUser| list(State(app.clone()), u).await.unwrap().0["targets"].as_array().unwrap().iter().map(|t| t["id"].as_i64().unwrap()).collect::<Vec<_>>();
        assert_eq!((ids(bob()).await, ids(admin()).await), (vec![3], vec![1, 2, 3]), "nothing was removed, and each reads their own");
        let Ok(changed) = update(State(app.clone()), bob(), Path(3), off()).await else { panic!("one's own is one's own to change") };
        assert_eq!((changed.0["target"]["id"].as_i64(), changed.0["target"]["enabled"].as_bool()), (Some(3), Some(false)));
        assert!(update(State(app.clone()), admin(), Path(3), off()).await.is_ok(), "an administrator may switch anybody's off");
        assert!(remove(State(app.clone()), bob(), Path(3)).await.is_ok());
        assert_eq!(ids(admin()).await, vec![1, 2]);
    }

    /// A test is sent at once, outside the queue, so it skipped the per-minute limit every other message keeps to: a
    /// loop of presses was a loop of messages to somebody's webhook. A person sends as many tests a minute as one
    /// destination may be sent anything: keyed by the destination, removing it and adding it again was a fresh minute.
    #[test]
    fn tests_sent_by_one_person_keep_to_one_minute() {
        for n in 0..PER_MINUTE {
            assert!(!test_too_soon("u-test-77", 6_000), "test {n} of the minute goes out");
        }
        assert!(test_too_soon("u-test-77", 6_000), "a destination made again is the same person's minute");
        assert!(!test_too_soon("u-test-78", 6_000), "another person has their own minute");
    }

    #[test]
    fn the_field_beside_the_address_is_checked_the_way_its_own_service_writes_it() {
        assert!(clean_topic(Channel::Ntfy, "finstats-abc_1").is_ok());
        assert!(clean_topic(Channel::Ntfy, "with/a/slash").is_err(), "an ntfy topic goes in a URL");
        assert!(clean_topic(Channel::Telegram, "-1001234567890").is_ok(), "a group chat id is negative");
        assert!(clean_topic(Channel::Telegram, "@finstats_news").is_ok(), "a channel may be given by name");
        assert!(clean_topic(Channel::Telegram, "my chat").is_err());
        assert!(clean_topic(Channel::Pushover, "uQiRzpo4DXghDmr9QzzfQu27cmVRsG").is_ok());
        assert!(clean_topic(Channel::Pushover, "not a key").is_err());
        assert!(clean_topic(Channel::Email, "me@example.com").is_ok());
        assert!(clean_topic(Channel::Email, "me at example.com").is_err());
        assert!(clean_topic(Channel::Email, "me@example").is_err(), "a mailbox needs a domain that resolves");
    }

    /// The form puts a refusal under the field it names, never by finding a field's name in the words: the words are in
    /// the reader's language.
    #[tokio::test]
    async fn a_refusal_about_one_field_says_which_field() {
        let user = admin();
        let field = |v: Value| describe(body(v), None, &user).err().expect("refused").field;
        assert_eq!(field(json!({ "kind": "ntfy", "url": "https://ntfy.sh", "topic": "with/a/slash" })), Some("topic"));
        assert_eq!(field(json!({ "kind": "ntfy", "url": "ftp://ntfy.sh", "topic": "abc" })), Some("url"));
        assert_eq!(field(json!({ "kind": "gotify", "url": "http://192.168.1.10:8070" })), Some("secret"));
        assert_eq!(field(json!({ "kind": "email", "url": "smtps://smtp.example.com", "topic": "me@example.com", "options": { "from": "finstats" } })), Some("from"));
        assert_eq!(field(json!({ "kind": "pigeon" })), None, "a kind the form never offers is no field's");

        let answer = |e: FormError| async {
            let resp = axum::response::IntoResponse::into_response(e);
            serde_json::from_slice::<Value>(&axum::body::to_bytes(resp.into_body(), 4096).await.unwrap()).unwrap()
        };
        assert_eq!(answer(FormError::at("topic", "Enter the topic")).await, json!({ "error": "Enter the topic", "field": "topic" }));
        assert_eq!(answer(ApiError::bad_request("At most 20 destinations").into()).await, json!({ "error": "At most 20 destinations" }));
    }

    #[test]
    fn a_letter_needs_a_sender_and_keeps_only_what_its_own_channel_asked_for() {
        let user = admin();
        let full = json!({ "kind": "email", "url": "smtps://smtp.example.com", "topic": "me@example.com",
                           "options": { "from": "finstats@example.com", "username": "finstats", "bcc": "someone@example.com" } });
        let t = describe(body(full), None, &user).expect("a destination that says everything");
        assert_eq!(t.option("from"), "finstats@example.com");
        assert_eq!(t.option("username"), "finstats");
        assert_eq!(t.option("bcc"), "", "a field this kind of destination never asked for is not stored");

        let no_sender = json!({ "kind": "email", "url": "smtps://smtp.example.com", "topic": "me@example.com" });
        assert!(describe(body(no_sender), None, &user).is_err(), "there is nothing to send a letter as");
        let bad_sender = json!({ "kind": "email", "url": "smtps://smtp.example.com", "topic": "me@example.com", "options": { "from": "finstats" } });
        assert!(describe(body(bad_sender), None, &user).is_err());
        // A channel whose address is its service's own is filled in rather than asked for.
        let telegram = json!({ "kind": "telegram", "secret": "123:abc", "topic": "-1001234567890" });
        assert_eq!(describe(body(telegram), None, &user).expect("a telegram destination").url(), "https://api.telegram.org");
    }

    #[test]
    fn what_a_destination_is_called_in_the_list_says_which_one_it_is_and_never_its_token() {
        let mut t = target(1, None, &[]);
        t.channel = Channel::Telegram;
        t.url = "https://api.telegram.org".into();
        t.secret = "123456:AAH-bot-token".into();
        t.topic = Some("-1001234567890".into());
        assert_eq!(t.shown(), "api.telegram.org/-1001234567890", "which chat, never the bot token that reaches it");

        t.channel = Channel::Email;
        t.url = "smtps://smtp.example.com:465".into();
        t.topic = Some("me@example.com".into());
        assert_eq!(t.shown(), "me@example.com via smtp.example.com:465");

        t.channel = Channel::Pushover;
        t.url = "https://api.pushover.net".into();
        t.topic = Some("uQiRzpo4DXghDmr9QzzfQu27cmVRsG".into());
        assert_eq!(t.shown(), "api.pushover.net/…", "a Pushover user key is half of what it takes to send");
    }

    /// The household's own public address is home by FinStats' own rule, and from inside it loops back to the router and
    /// whatever it forwards. An address written in IPv6 is looked at as the address it is, public or not, and a name that
    /// cannot be looked up is refused in the same words as one inside, so a refusal does not say which names exist here.
    #[tokio::test]
    async fn a_personal_destination_may_not_point_at_the_household_s_own_address() {
        let home: [std::net::IpAddr; 1] = ["203.0.113.7".parse().unwrap()];
        assert!(public_addresses_outside("https://203.0.113.7/", &home).await.is_err(), "the household's own public address");
        assert!(public_addresses_outside("https://203.0.113.8/", &home).await.is_ok());
        assert!(crate::services::refused(&"203.0.113.7".parse().unwrap(), &home), "a name answering with it, as the resolver sees it");
        assert!(!crate::services::refused(&"203.0.113.8".parse().unwrap(), &home));
        assert_eq!(public_addresses_outside("https://[2001:4860:4860::8888]/hook", &[]).await.ok(), Some(vec!["2001:4860:4860::8888".parse().unwrap()]), "a public IPv6 address");
        assert!(public_addresses_outside("https://[fd00::1]/hook", &[]).await.is_err(), "a private IPv6 address");
        let said = |e: anyhow::Error, host: &str| e.to_string().replace(host, "HOST");
        let unknown = said(public_addresses_outside("https://no-such-host.invalid/", &[]).await.unwrap_err(), "no-such-host.invalid");
        let inside = said(public_addresses_outside("https://192.168.1.10/", &[]).await.unwrap_err(), "192.168.1.10");
        assert_eq!(unknown, inside, "a refusal tells which names exist on this network");
    }

    #[test]
    fn an_address_that_could_aim_the_request_elsewhere_is_refused() {
        assert!(clean_url("ftp://example.com/x", Channel::Webhook).is_err());
        assert!(clean_url("https://user:pass@example.com/x", Channel::Webhook).is_err());
        assert!(clean_url("https://example.com/x#y", Channel::Webhook).is_err());
        assert!(clean_url("https://ntfy.sh?token=abc", Channel::Ntfy).is_err(), "only a plain webhook may carry a query");
        assert_eq!(clean_url("https://example.com/hooks/x?token=abc", Channel::Webhook).unwrap(), "https://example.com/hooks/x?token=abc");
        assert_eq!(clean_url("ntfy.sh", Channel::Ntfy).unwrap(), "https://ntfy.sh", "a missing scheme is https, never something else");
        assert!(clean_url("https://example.com/api/webhooks/1/tok", Channel::Discord).is_err(), "that is not Discord");
        assert!(clean_url("https://discord.com/api/webhooks/123", Channel::Discord).is_err(), "half a Discord webhook is no webhook");
        assert!(clean_url("https://discord.com/api/webhooks/123/abc", Channel::Discord).is_ok());
        assert!(clean_url("http://discord.com/api/webhooks/1/t", Channel::Discord).is_err(), "a webhook's token in the clear");
        assert!(clean_url("http://hooks.slack.com/services/T0/B0/tok", Channel::Slack).is_err(), "a webhook's token in the clear");
        assert!(clean_url("https://example.com/services/T0/B0/tok", Channel::Slack).is_err(), "that is not Slack");
        assert!(clean_url("https://hooks.slack.com/services/T0", Channel::Slack).is_err(), "half a Slack webhook is no webhook");
        assert!(clean_url("https://hooks.slack.com/services/T0/B0/tok", Channel::Slack).is_ok());
        // A channel whose address is its service's own takes that one and nothing else.
        assert_eq!(clean_url("api.telegram.org", Channel::Telegram).unwrap(), "https://api.telegram.org");
        assert!(clean_url("https://telegram.example.com", Channel::Telegram).is_err(), "a token is not for somebody else's server");
        assert!(clean_url("http://api.pushover.net", Channel::Pushover).is_err(), "and never in the clear");
        // Mail is not HTTP at all, and FinStats will not send it in the clear.
        assert_eq!(clean_url("smtps://smtp.example.com:465", Channel::Email).unwrap(), "smtps://smtp.example.com:465");
        assert_eq!(clean_url("smtp.example.com", Channel::Email).unwrap(), "smtps://smtp.example.com", "a mail address with no scheme is the encrypted one");
        assert!(clean_url("https://smtp.example.com", Channel::Email).is_err());
        assert!(clean_url("smtps://user:pw@smtp.example.com", Channel::Email).is_err());
    }
}
