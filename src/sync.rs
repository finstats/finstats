//! Periodic copies of Jellyfin's users, libraries/items and server activity log.

use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};

use crate::db::{self, parse_ts, rusqlite::Connection, rusqlite::OptionalExtension, rusqlite::params};
use crate::jellyfin::Jellyfin;
use crate::media::{Streams, int, ticks_to_s, opt_str};
use crate::state::App;

const PAGE: usize = 500;
/// Titles a library read did not see, asked after by id this many at a time.
const CONFIRM_BY: usize = 100;
/// Library kinds that only reference items living in other libraries.
const SKIPPED_COLLECTIONS: [&str; 2] = ["boxsets", "playlists"];

/// Flags of one person asked for at a time (`user_items_page`).
const USER_ITEMS_PAGE: usize = 1000;

/// One paged read of Jellyfin: every id it has brought, and where its next page starts. **Every paged read goes
/// through one** ("Library reads" 14), so the rule for when a read is over is written once: each loop keeps its own
/// question and what it does with a page, and says for itself what a page that brought nothing new means to it.
struct Pages {
    seen: std::collections::HashSet<String>,
    at: usize,
    size: usize,
}

/// What one page was, for the read it is a page of.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Page {
    /// A full page that brought something new: there may be another.
    More,
    /// A page shorter than was asked for that brought something new: the last one.
    Last,
    /// No entries at all: the end, with nothing to keep.
    Empty,
    /// Entries, and not one id this read had not seen: the same page again from a server or proxy ignoring
    /// `StartIndex`, or a page of nothing readable. A read whose pages are kept as the whole (what somebody may see,
    /// their played and favourite flags) is broken by it, and keeps what it had rather than store part as all; one
    /// that only adds to what is stored may stop there.
    Repeated,
}

impl Pages {
    fn new(size: usize) -> Self {
        Self { seen: Default::default(), at: 0, size }
    }

    /// Where the next page starts: how many entries the pages taken so far held. A repeated page is not taken.
    fn at(&self) -> usize {
        self.at
    }

    /// One page of `got` entries, with the ids that could be read from them. Every id is visited: stopping at the
    /// first new one would miss a repeat on the page after.
    fn took(&mut self, ids: impl Iterator<Item = String>, got: usize) -> Page {
        let mut added = false;
        for id in ids {
            added |= self.seen.insert(id);
        }
        if got == 0 {
            return Page::Empty;
        }
        if !added {
            return Page::Repeated;
        }
        self.at += got;
        if got < self.size { Page::Last } else { Page::More }
    }
}

/// Whether a read is a trustworthy basis for removing what it did not return. `items_page` turns
/// anything it cannot parse into an empty list, so a Jellyfin upgrade that changed the response shape,
/// or an error dressed as `200 {"Items":[]}`, would otherwise silently wipe a library. But this guard
/// exists for that "Jellyfin broke my program" case, **not** for ordinary churn: a small library
/// genuinely losing most of its items (a handful of clips whose files went) must not be mistaken for a
/// fault, or the guard turns a normal day into an outage. So only a *clearly* broken read is refused:
/// a library big enough to matter read back completely empty, or a big one gutted to almost nothing.
/// Everything else applies as before. `FINSTATS_ALLOW_LIBRARY_SHRINK=1` waves even a refused one
/// through, after genuinely emptying a large library, say.
const EMPTY_FLOOR: i64 = 200; // a fully-empty read is only alarming once a library is at least this big
const WIPE_FLOOR: i64 = 1000; // ...and a partial gutting only when it would remove at least this many
pub(crate) fn trustworthy_removal(seen: usize, current: i64) -> bool {
    if current <= 0 {
        return true; // nothing stored yet: a first sync, or a genuinely new set.
    }
    let seen = seen as i64;
    if seen == 0 {
        // A sizeable library read back completely empty is the classic broken read; a tiny one going
        // empty is just a tiny one going empty.
        return current < EMPTY_FLOOR;
    }
    // Otherwise refuse only a large, near-total wipe: a four-figure loss that leaves under a twentieth
    // of the library standing. A big library dropping to a handful is a fault; ordinary churn is not.
    let would_remove = current - seen;
    !(would_remove >= WIPE_FLOOR && seen.saturating_mul(20) < current)
}

/// How many of a library's titles FinStats holds as there, for the guard against a broken read: only those a library read
/// stored (`updated_at` is its time, 0 for a title only an import brought). Counted with imported ones, a backup of
/// invented titles made every read look broken and halted FinStats at every start.
pub(crate) fn held_by_reads(c: &Connection, library_id: &str) -> Result<i64> {
    Ok(c.query_row("SELECT COUNT(*) FROM items WHERE library_id = ?1 AND removed = 0 AND updated_at > 0", [library_id], |r| r.get(0))?)
}

/// A whole set gone at once (Jellyfin listing zero libraries, or zero users, where FinStats holds
/// some) is a broken read (an auth failure, an API change), never a normal day: you do not lose every
/// library at once. Unlike the item guard there is no "big enough to matter" floor, because a set going
/// entirely empty is the catastrophe whatever its size. Losing *some* (one library of five) is normal.
fn whole_set_vanished(seen: usize, current: i64) -> bool {
    current > 0 && seen == 0
}

fn allow_shrink() -> bool {
    std::env::var("FINSTATS_ALLOW_LIBRARY_SHRINK").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// The tasks that read from Jellyfin. (`services::TASKS` are the ones that read from Sonarr and friends.)
pub const TASKS: [&str; 6] = ["sync_users", "sync_libraries", "sync_events", "sync_server", "sync_userdata", "sync_changes"];

/// Runs a task unless it is already running. Returns false in that case.
pub fn spawn(app: &App, id: &'static str) -> bool {
    spawn_within(app, id, None)
}

/// `spawn`, stopped once it has run for `limit` (`schedule::within`): the time limit of the trigger that started it.
pub fn spawn_within(app: &App, id: &'static str, limit: Option<Duration>) -> bool {
    if !TASKS.contains(&id) {
        return false;
    }
    let Some(jf) = app.jellyfin() else { return false };
    crate::schedule::start(app, id, &crate::i18n::t("server.sync.starting", &[]), limit, true, move |app| async move {
        match id {
            "sync_users" => sync_users(&app, &jf).await,
            "sync_libraries" => {
                let done = sync_libraries(&app, &jf).await;
                announce_new_items(&app).await;
                // An episode arriving is also how a request becomes watchable, and how a watchlist gets what it waited for.
                crate::seerr::check_available(&app).await;
                crate::watchlist::check_arrivals(&app).await;
                done
            }
            "sync_events" => {
                let done = sync_events(&app, &jf).await;
                // New sign-ins are new sightings, and several failed ones in a row are news of their own.
                crate::security::check(&app, None).await;
                crate::security::check_sign_ins(&app).await;
                done
            }
            "sync_server" => sync_server(&app, &jf).await,
            "sync_userdata" => sync_userdata(&app, &jf).await,
            "sync_changes" => {
                let done = sync_changes(&app, &jf).await;
                announce_new_items(&app).await;
                crate::watchlist::check_arrivals(&app).await;
                done
            }
            other => Err(anyhow!("unknown task {other}")),
        }
    })
}

/// After a library read: what arrived, as notifications. Never a reason for the read to fail.
async fn announce_new_items(app: &App) {
    let bus_app = app.clone();
    let done = app.db.call(move |c| {
        let bus = crate::notify::Fanout::of(c, &bus_app)?;
        crate::recent::announce(c, &bus)
    }).await;
    match done {
        Ok(n) if n > 0 => app.notify_wake.notify_one(),
        Ok(_) => {}
        Err(e) => tracing::warn!("could not announce what arrived: {e:#}"),
    }
}

/// In December, each person's year in review is ready: say so, once. Outside December it reads nothing.
async fn announce_ready_year(app: &App) {
    let bus_app = app.clone();
    let done = app.db.call(move |c| {
        let today: String = c.query_row("SELECT date('now', 'localtime')", [], |r| r.get(0))?;
        let today = crate::dates::day(&today).context("today")?;
        if today.month() != 12 {
            return Ok(0);
        }
        let bus = crate::notify::Fanout::of(c, &bus_app)?;
        crate::recap::announce_ready(c, &bus, today, bus_app.settings().min_play_s)
    }).await;
    match done {
        Ok(n) if n > 0 => app.notify_wake.notify_one(),
        Ok(_) => {}
        Err(e) => tracing::warn!("could not announce the year in review: {e:#}"),
    }
}

/// Housekeeping that is not a job of its own: the server's name and version, a GeoIP file dropped in by hand,
/// whether every connection still answers, the audit log's age.
const HOUSEKEEPING_EVERY_S: i64 = 900;
const SCAN_CHECK_EVERY_S: i64 = 300;

/// Write a backup in the background and thin out old ones. Returns false when one is already being written. One a
/// manager asked for (`by_manager`) is counted apart when pruning ([`crate::backup::prune`]).
pub fn run_backup(app: &App, actor: Option<crate::audit::Actor>, by_manager: bool) -> bool {
    const ID: &str = "backup";
    let Some(run) = app.tasks.start(ID, &crate::i18n::t("server.sync.writing_backup", &[])) else { return false };
    let app = app.clone();
    let automatic = actor.is_none();
    // The work is blocking; it runs inside a future that carries the language of whoever asked for it (none, for a
    // trigger), polled to its end on the blocking thread, so what the backup says is said in that language.
    let job = crate::i18n::carry(async move {
        let dir = crate::backup::dir(&app.data_dir);
        // A panic is a failed backup, not a job left "running" for good (`schedule::caught`'s reason).
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::backup::export(&app.db, &dir, Some((&app.tasks, ID))).and_then(|made| {
            let removed = prune_backups(&app.db, &dir, app.settings().backup_keep.clamp(1, 100) as usize, by_manager.then_some(made.name.as_str()))?;
            tracing::info!("{} backup written: {} ({} plays){}", if automatic { "automatic" } else { "manual" }, made.name, made.plays,
                if removed > 0 { format!("; removed {removed} old") } else { String::new() });
            Ok((said_backup(made.plays, made.size_bytes), serde_json::to_value(&made).ok()))
        })))
        .unwrap_or_else(|_| Err(anyhow!(crate::i18n::t("server.sync.backup_panicked", &[]))));
        if let Ok(c) = app.db.conn() {
            let who = actor.unwrap_or_default();
            let entry = match &outcome {
                Ok((_, made)) => crate::audit::Entry::new("backup_made", who).target(made.as_ref().and_then(|m| m["name"].as_str()).unwrap_or("").to_string())
                    .detail(serde_json::json!({ "trigger": if automatic { "schedule" } else { "request" }, "plays": made.as_ref().and_then(|m| m["plays"].as_i64()), "size_bytes": made.as_ref().and_then(|m| m["size_bytes"].as_i64()) })),
                Err(e) => crate::audit::Entry::new("backup_made", who).detail(serde_json::json!({ "trigger": if automatic { "schedule" } else { "request" }, "error": format!("{e:#}") })).outcome("failed"),
            };
            crate::audit::record_quietly(&c, &entry);
        }
        if let Err(e) = &outcome {
            tracing::error!("backup failed: {e:#}");
            let (app, message) = (app.clone(), format!("{e:#}"));
            tokio::spawn(async move { crate::notify::backup_failed(&app, &message).await });
        }
        run.finish(outcome);
    });
    tokio::task::spawn_blocking(move || tokio::runtime::Handle::current().block_on(job));
    true
}

/// Prune the backups, `made` being the one a manager just asked for, if it was. The names asked for by hand are kept in
/// the database, so a restart does not count them among the administrator's; a name no longer on disk is forgotten.
fn prune_backups(db: &crate::db::Db, dir: &std::path::Path, keep: usize, made: Option<&str>) -> Result<usize> {
    let c = db.conn()?;
    let mut requested: std::collections::HashSet<String> =
        crate::db::get_setting(&c, crate::backup::REQUESTED_KEY)?.and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default();
    requested.extend(made.map(str::to_string));
    let removed = crate::backup::prune(dir, keep, &requested);
    requested.retain(|name| dir.join(name).exists());
    crate::db::set_setting(&c, crate::backup::REQUESTED_KEY, &serde_json::to_string(&requested)?)?;
    Ok(removed)
}

/// "1,390 plays, 12.5 MB": what a backup holds, in the language of the request.
fn said_backup(plays: i64, bytes: u64) -> String {
    let mb = format!("{:.1}", bytes as f64 / 1e6);
    let mb = if crate::i18n::current().starts_with("en") { mb } else { mb.replace('.', ",") };
    crate::i18n::t("server.sync.backup_written", &[("count", plays.into()), ("size", mb.into())])
}

/// Runs every job on its triggers (`schedule`), looking once a minute or when woken. FinStats only ever *reads*
/// from Jellyfin; it never starts a scan there, and "after Jellyfin's library scan" waits for Jellyfin's own.
pub async fn scheduler(app: App) {
    let mut last_housekeeping = 0i64;
    let mut last_scan_check = 0i64;
    // Jellyfin's "Scan Media Library": (running now, when it last finished), from the last read of its task list.
    let mut scan: Option<(bool, Option<i64>)> = None;
    // A library read due while Jellyfin scans waits for the scan to end: read now, it would be half old, half new.
    let mut deferred_library = false;
    // The scan end each job last ran after, by Jellyfin's own clock (`schedule::Moment::scan_followed`).
    let mut followed: std::collections::HashMap<&'static str, i64> = std::collections::HashMap::new();
    let newest_backup = crate::backup::newest_at(&crate::backup::dir(&app.data_dir));
    let known = app
        .db
        .call(move |c| {
            let library_read = db::get_setting(c, "library_synced_at")?.and_then(|v| v.parse().ok());
            Ok(crate::schedule::seed(crate::schedule::load_runs(c)?, library_read, newest_backup))
        })
        .await;
    match known {
        Ok(runs) => app.tasks.remember(runs),
        Err(e) => tracing::warn!("could not read when the jobs last ran: {e:#}"),
    }
    let mut saved = String::new();
    let mut from = db::now();
    let mut startup = true;
    loop {
        let now = db::now();
        let jf = app.jellyfin();
        if let Some(jf) = &jf {
            if now - last_housekeeping >= HOUSEKEEPING_EVERY_S {
                last_housekeeping = now;
                refresh_server_info(&app).await;
                announce_ready_year(&app).await;
                crate::geo::pick_up(&app).await;
                crate::services::check_all(&app).await;
                // A year of FinStats' own audit log is enough to answer "who changed this in spring".
                let _ = app.db.call(|c| crate::audit::thin(c, db::now())).await;
                // What a person deleted thirty days ago goes for good.
                crate::trash::purge(&app).await;
                // A Tautulli backup holds every Plex user's tokens: one left waiting for its wires does not wait for ever.
                if crate::tautulli::sweep(&app.data_dir, Duration::from_secs(6 * 3600)) {
                    tracing::info!("removed a Tautulli backup that waited six hours for its wires");
                }
            }
            if now - last_scan_check >= SCAN_CHECK_EVERY_S {
                last_scan_check = now;
                // One read, two answers: whether a scan is on, and where every running job has got to.
                // Timing a run costs nothing once the list is in hand, and it is what lets the Jellyfin
                // jobs card open on an estimate instead of on an ellipsis.
                scan = match jf.scheduled_tasks().await {
                    Ok(tasks) => {
                        crate::jobs::observe(&app, &tasks);
                        crate::jellyfin::scan_status(&tasks)
                    }
                    Err(_) => None, // Jellyfin unreachable; the collector already reports that
                };
            }
        }
        let scanning = matches!(scan, Some((true, _)));
        let look = crate::schedule::Look { from, to: now, startup, scan_done: match scan { Some((false, done)) => done, _ => None } };
        for (task, limit) in crate::schedule::due(&app.settings(), &app.tasks.snapshot(), &look, &followed, &crate::dates::zone()) {
            start_scheduled(&app, task, limit, scanning, &mut deferred_library).await;
            // Whatever set it off, the job now runs after this scan: the scan is not followed a second time.
            if let Some(done) = look.scan_done {
                followed.insert(task, done);
            }
        }
        if deferred_library && !scanning && spawn(&app, "sync_libraries") {
            deferred_library = false;
            if let Some(done) = look.scan_done {
                followed.insert("sync_libraries", done);
            }
            tracing::info!("Jellyfin's library scan is over; reading the library");
        }
        // What each job last did, kept for the next start, written only when something finished since.
        let snapshot = app.tasks.snapshot();
        let finished = serde_json::to_string(&snapshot.iter().map(|t| (t.id, t.finished_at)).collect::<Vec<_>>()).unwrap_or_default();
        if finished != saved {
            match app.db.call(move |c| crate::schedule::save_runs(c, &snapshot)).await {
                Ok(_) => saved = finished,
                Err(e) => tracing::warn!("could not keep when the jobs last ran: {e:#}"),
            }
        }
        (from, startup) = (now, false);
        tokio::select! {
            _ = app.wake.notified() => { last_scan_check = 0; }
            _ = tokio::time::sleep(Duration::from_secs(60)) => {}
        }
    }
}

/// Starts one job a trigger set off, if there is anything for it to do: a job that reads from a service nobody
/// connected, or a backup of a database without a single play, is skipped rather than run to say so.
async fn start_scheduled(app: &App, task: &'static str, limit_s: Option<i64>, scanning: bool, deferred_library: &mut bool) {
    let limit = limit_s.map(|s| Duration::from_secs(s.max(0) as u64));
    match task {
        "sync_libraries" if scanning => {
            if !*deferred_library {
                tracing::info!("the library read waits for Jellyfin's library scan to finish");
            }
            *deferred_library = true;
        }
        "backup" => {
            let has_plays = app.db.call(|c| Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM playbacks)", [], |r| r.get::<_, bool>(0))?)).await.unwrap_or(false);
            if has_plays {
                run_backup(app, None, false);
            }
        }
        "geoip" => {
            crate::geo::download_if_stale(app);
        }
        "sync_upcoming" | "sync_grabs" if crate::services::enabled(app, crate::services::Kind::is_arr).is_empty() => {}
        "sync_requests" if !crate::seerr::connected(app) => {}
        t if TASKS.contains(&t) => {
            spawn_within(app, t, limit);
        }
        t => {
            crate::services::spawn_within(app, t, limit);
        }
    }
}

async fn refresh_server_info(app: &App) {
    let Some(jf) = app.jellyfin() else { return };
    let Ok(info) = jf.system_info().await else { return };
    let (name, version, id) = (opt_str(&info["ServerName"]), opt_str(&info["Version"]), opt_str(&info["Id"]));
    // Kept with the server (`servers`), then said as FinStats calls it: the owner's own name for it, when it has one.
    let called = app
        .db
        .call(move |c| {
            crate::servers::heard(c, crate::ids::FIRST, name.as_deref(), version.as_deref(), id.as_deref())?;
            crate::servers::named(c, crate::ids::FIRST)
        })
        .await;
    if let (Ok(Some((name, version))), Some(c)) = (called, app.config.write().unwrap().as_mut()) {
        c.server_name = name;
        c.server_version = version;
    }
}

// ---------------------------------------------------------------- users

/// One read of Jellyfin's users, written down. `Some(known)` = refused: the read came back empty where
/// FinStats knows people, which is a broken read, not everybody deleted.
pub(crate) fn store_users(c: &mut Connection, users: &[Value], shrink_ok: bool, now: i64) -> Result<Option<i64>> {
    let tx = c.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO users(id, name, is_admin, is_disabled, image_tag, last_login_at, last_activity_at, removed, updated_at, remote_access)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, is_admin = excluded.is_admin,
                is_disabled = excluded.is_disabled, image_tag = excluded.image_tag, remote_access = excluded.remote_access,
                last_login_at = excluded.last_login_at, last_activity_at = excluded.last_activity_at,
                removed = 0, updated_at = excluded.updated_at",
        )?;
        for u in users {
            let Some(id) = u["Id"].as_str() else { continue };
            stmt.execute(params![
                crate::ids::from_first(id),
                u["Name"].as_str().unwrap_or("Unknown"),
                u["Policy"]["IsAdministrator"].as_bool().unwrap_or(false),
                // Fails closed, as being an administrator does: a read that does not say is no leave to sign in.
                u["Policy"]["IsDisabled"].as_bool().unwrap_or(true),
                opt_str(&u["PrimaryImageTag"]),
                u["LastLoginDate"].as_str().and_then(parse_ts),
                u["LastActivityDate"].as_str().and_then(parse_ts),
                now,
                crate::jellyfin::remote_access(u),
            ])?;
            // What of the library Jellyfin lets them see, read with who they are.
            crate::access::store(&tx, &crate::ids::from_first(id), &crate::access::policy(u))?;
        }
    }
    // The same guard as libraries and items: an empty /Users where FinStats knows people is a
    // broken read, not everyone deleted, so do not mark them all removed.
    // Counted by the ids it could read, not by entries: a reshaped answer is everybody in keys FinStats
    // does not know, and that is a broken read too.
    let seen: Vec<String> = users.iter().filter_map(|u| u["Id"].as_str()).map(crate::ids::from_first).collect();
    let current: i64 = tx.query_row("SELECT COUNT(*) FROM users WHERE removed = 0", [], |r| r.get(0))?;
    if !shrink_ok && whole_set_vanished(seen.len(), current) {
        tx.rollback()?;
        return Ok(Some(current));
    }
    // Removed = not in this read, by id. Comparing `updated_at` with a clock in whole seconds could not
    // tell a row this read wrote from one the read before it wrote in the same second, and a session now
    // ends with its user's removal, so a deleted user must be seen as deleted by the read that missed them.
    tx.execute("UPDATE users SET removed = 1 WHERE removed = 0 AND id NOT IN (SELECT value FROM json_each(?1))", [serde_json::to_string(&seen)?])?;
    crate::auth::users_were_read(&tx, now)?;
    tx.commit()?;
    Ok(None)
}

async fn sync_users(app: &App, jf: &Jellyfin) -> Result<String> {
    app.tasks.update("sync_users", crate::i18n::t("server.sync.fetching_users", &[]), None);
    let users = jf.users().await?;
    let count = users.iter().filter(|u| u["Id"].is_string()).count();
    let shrink_ok = allow_shrink();
    let refused = app.db.call(move |c| store_users(c, &users, shrink_ok, db::now())).await?;
    if let Some(current) = refused {
        let msg = crate::i18n::t("server.sync.users_refused", &[("count", count.into()), ("current", current.into())]);
        app.request_halt(msg.clone());
        return Err(anyhow!(msg));
    }
    // A policy that hides titles and changed since its list was read: ask Jellyfin for that person's list now, not at the
    // next library read. Until then they see nothing of the library.
    read_visible(app, jf, true).await;
    // Who is an administrator, disabled or gone is what Jellyfin just said: open live connections re-read who they speak for.
    app.live_feed.recheck();
    Ok(crate::i18n::t("server.sync.users_read", &[("count", count.into())]))
}

/// Ask Jellyfin, as each person something hides titles from, which titles it lists for them (`access.rs`), and keep the
/// answer. `stale_only` asks only for those whose list was read under another policy, or never. A failure keeps what was
/// there and is logged: a person whose list is out of date sees nothing of the library until it is read, never more.
async fn read_visible(app: &App, jf: &Jellyfin, stale_only: bool) {
    let people = match app.db.call(move |c| crate::access::to_list(c, stale_only)).await {
        Ok(p) => p,
        Err(e) => return tracing::warn!("reading who has titles hidden from them failed: {e:#}"),
    };
    if people.is_empty() {
        return;
    }
    let known = match app.db.call(|c| {
        let mut stmt = c.prepare("SELECT id FROM libraries WHERE removed = 0")?;
        let ids = stmt.query_map([], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
        Ok(ids)
    }).await {
        Ok(l) => l,
        Err(e) => return tracing::warn!("reading the libraries failed: {e:#}"),
    };
    for (user_id, hides, opened) in people {
        // The libraries FinStats reads that this person may open: a library the policy names and FinStats does not read
        // (a collection of collections, one since deleted) is nothing to ask about.
        let libraries: Vec<&String> = known.iter().filter(|l| opened.as_ref().is_none_or(|o| o.contains(l))).collect();
        let mut ids: Vec<String> = vec![];
        let mut failed = false;
        'libraries: for lib in &libraries {
            let mut pages = Pages::new(PAGE);
            loop {
                match jf.visible_page(lib, &user_id, pages.at(), PAGE).await {
                    Ok(page) => {
                        let got = page.len();
                        match pages.took(page.iter().cloned(), got) {
                            // The same page again is a broken read: what they may see is kept as it was, not cut short.
                            Page::Repeated => {
                                tracing::warn!("reading what Jellyfin lets one person see failed: the same page came back again");
                                failed = true;
                                break 'libraries;
                            }
                            Page::Empty => break,
                            Page::Last => {
                                ids.extend(page);
                                break;
                            }
                            Page::More => ids.extend(page),
                        }
                    }
                    Err(e) => {
                        tracing::warn!("reading what Jellyfin lets one person see failed: {e:#}");
                        failed = true;
                        break 'libraries;
                    }
                }
            }
        }
        if failed {
            continue;
        }
        if let Err(e) = app.db.call(move |c| crate::access::store_visible(c, &user_id, &hides, &ids)).await {
            tracing::warn!("keeping what Jellyfin lets one person see failed: {e:#}");
        }
    }
}

// ---------------------------------------------------------------- libraries & items

/// `false` when there was nothing to store: an entry without an id.
pub fn upsert_item(conn: &Connection, library_id: &str, it: &Value, now: i64) -> Result<bool> {
    let Some(id) = it["Id"].as_str() else { return Ok(false) };
    let source = &it["MediaSources"][0];
    let streams = Streams::extract(&source["MediaStreams"], &Value::Null);
    let genres = crate::media::genres(&it["Genres"]);
    let provider_ids = it["ProviderIds"].as_object().filter(|p| !p.is_empty()).map(|_| it["ProviderIds"].to_string());
    let studios = it["Studios"]
        .as_array()
        .and_then(|a| crate::media::genres(&a.iter().map(|x| x["Name"].clone()).collect()));
    let framerate = source["MediaStreams"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["Type"].as_str() == Some("Video")))
        .and_then(|v| v["AverageFrameRate"].as_f64().or_else(|| v["RealFrameRate"].as_f64()))
        .map(|f| (f * 1000.0).round() / 1000.0);
    conn.prepare_cached(
        "INSERT INTO items(id, library_id, type, name, series_id, season_id, series_name, index_number, parent_index_number,
            album, album_artist, runtime_s, production_year, premiere_date, date_created, community_rating, official_rating,
            genres, overview, image_tag, backdrop_tag, container, path, size_bytes, bitrate,
            video_codec, width, height, video_range, audio_codec, audio_channels, provider_ids, studios, bit_depth, framerate, audio_languages, subtitle_languages, original_title, index_number_end, original_language, tags, removed, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23,
            ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?33, ?34, ?35, ?36, ?37, ?38, ?39, ?40, ?41, ?42, 0, ?32)
         ON CONFLICT(id) DO UPDATE SET library_id = excluded.library_id, type = excluded.type, name = excluded.name,
            series_id = excluded.series_id, season_id = excluded.season_id, series_name = excluded.series_name,
            index_number = excluded.index_number, parent_index_number = excluded.parent_index_number,
            album = excluded.album, album_artist = excluded.album_artist, runtime_s = excluded.runtime_s,
            production_year = excluded.production_year, premiere_date = excluded.premiere_date,
            date_created = excluded.date_created, community_rating = excluded.community_rating,
            official_rating = excluded.official_rating, genres = excluded.genres, overview = excluded.overview,
            image_tag = excluded.image_tag, backdrop_tag = excluded.backdrop_tag, container = excluded.container,
            path = excluded.path, size_bytes = excluded.size_bytes, bitrate = excluded.bitrate,
            video_codec = excluded.video_codec, width = excluded.width, height = excluded.height,
            video_range = excluded.video_range, audio_codec = excluded.audio_codec,
            audio_channels = excluded.audio_channels, provider_ids = excluded.provider_ids, studios = excluded.studios,
            bit_depth = excluded.bit_depth, framerate = excluded.framerate,
            audio_languages = excluded.audio_languages, subtitle_languages = excluded.subtitle_languages, original_title = excluded.original_title,
            index_number_end = excluded.index_number_end, original_language = excluded.original_language, tags = excluded.tags, removed = 0, updated_at = excluded.updated_at",
    )?
    .execute(params![
        crate::ids::from_first(id),
        library_id,
        it["Type"].as_str().unwrap_or("Unknown"),
        it["Name"].as_str().unwrap_or("Unknown"),
        it["SeriesId"].as_str().map(crate::ids::from_first),
        it["SeasonId"].as_str().map(crate::ids::from_first),
        opt_str(&it["SeriesName"]),
        crate::playback::index_number(&it["IndexNumber"]),
        crate::playback::index_number(&it["ParentIndexNumber"]),
        opt_str(&it["Album"]),
        opt_str(&it["AlbumArtist"]),
        ticks_to_s(&it["RunTimeTicks"]),
        it["ProductionYear"].as_i64(),
        opt_str(&it["PremiereDate"]),
        it["DateCreated"].as_str().and_then(parse_ts),
        it["CommunityRating"].as_f64(),
        opt_str(&it["OfficialRating"]),
        genres,
        opt_str(&it["Overview"]),
        opt_str(&it["ImageTags"]["Primary"]),
        opt_str(&it["BackdropImageTags"][0]),
        opt_str(&source["Container"]).or_else(|| opt_str(&it["Container"])),
        opt_str(&it["Path"]).or_else(|| opt_str(&source["Path"])),
        crate::media::size(&source["Size"]),
        int(&source["Bitrate"]),
        streams.video_codec,
        streams.width,
        streams.height,
        streams.video_range,
        streams.audio_codec,
        streams.audio_channels,
        now,
        provider_ids,
        studios,
        streams.bit_depth,
        framerate,
        crate::media::track_languages(&source["MediaStreams"], "Audio"),
        crate::media::track_languages(&source["MediaStreams"], "Subtitle"),
        opt_str(&it["OriginalTitle"]),
        crate::playback::index_number(&it["IndexNumberEnd"]),
        it["OriginalLanguage"].as_str().and_then(crate::media::language_code),
        crate::media::tags(&it["Tags"]),
    ])?;
    Ok(true)
}

/// How many actors per title are kept: the billed cast, not every walk-on.
const MAX_ACTORS: usize = 12;

/// Replaces what is known about one title's actors and directors with Jellyfin's current answer.
pub fn store_people(conn: &Connection, it: &Value) -> Result<()> {
    let Some(item_id) = it["Id"].as_str().map(crate::ids::from_first) else { return Ok(()) };
    conn.prepare_cached("DELETE FROM item_people WHERE item_id = ?1")?.execute([&item_id])?;
    let Some(people) = it["People"].as_array() else { return Ok(()) };
    let mut actors = 0usize;
    for (sort, p) in people.iter().enumerate() {
        let kind = match p["Type"].as_str() {
            Some("Actor") if actors < MAX_ACTORS => {
                actors += 1;
                "Actor"
            }
            Some("Director") => "Director",
            _ => continue,
        };
        let (Some(person_id), Some(name)) = (p["Id"].as_str().map(crate::ids::from_first), opt_str(&p["Name"])) else { continue };
        conn.prepare_cached(
            "INSERT OR IGNORE INTO item_people(item_id, person_id, kind, name, role, sort, has_image, image_tag) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?
        .execute(params![item_id, person_id, kind, name, opt_str(&p["Role"]), sort as i64, opt_str(&p["PrimaryImageTag"]).is_some(), opt_str(&p["PrimaryImageTag"])])?;
    }
    Ok(())
}

/// Plays recorded before their item was known get their library (and type details) filled in.
/// Everything the library can tell a play that the play did not already know. Runs after every
/// library read as well as after an import, because history is often imported first: a tracker that
/// records no item type (neither Jellystat nor Streamystats does) leaves rows guessed or unknown,
/// and an episode has no season or episode number until something knows the library.
///
/// **Every statement names what it can fill** (its `EXISTS`): this runs at every library read, hourly look, import and
/// restore, and a play whose title the library does not hold (an orphan, a stand-in for a Plex title) stays unfilled
/// for good, so without it every such play is written again each time, under the write lock. And a number the library
/// does not have never replaces one the play came with.
pub fn backfill_playbacks(conn: &Connection) -> Result<Vec<String>> {
    conn.execute_batch(
        "UPDATE playbacks SET library_id = COALESCE(
                (SELECT library_id FROM items WHERE items.id = playbacks.item_id),
                (SELECT library_id FROM items WHERE items.id = playbacks.series_id))
         WHERE library_id IS NULL
           AND EXISTS (SELECT 1 FROM items WHERE items.id IN (playbacks.item_id, playbacks.series_id) AND items.library_id IS NOT NULL);
         UPDATE playbacks SET runtime_s = (SELECT runtime_s FROM items WHERE items.id = playbacks.item_id)
         WHERE runtime_s IS NULL
           AND EXISTS (SELECT 1 FROM items WHERE items.id = playbacks.item_id AND items.runtime_s IS NOT NULL);

         UPDATE playbacks SET
            season_number  = COALESCE((SELECT parent_index_number FROM items WHERE items.id = playbacks.item_id), season_number),
            episode_number = (SELECT index_number FROM items WHERE items.id = playbacks.item_id)
         WHERE item_type = 'Episode' AND episode_number IS NULL
           AND EXISTS (SELECT 1 FROM items WHERE items.id = playbacks.item_id
                        AND (items.index_number IS NOT NULL
                             OR (items.parent_index_number IS NOT NULL AND items.parent_index_number IS NOT playbacks.season_number)));

         -- Only for history that was imported: a play FinStats watched itself was typed by the
         -- session as it happened, and that is the better answer if the two ever disagree.
         UPDATE playbacks SET item_type = (SELECT type FROM items WHERE items.id = playbacks.item_id)
         WHERE source <> 'live' AND item_type <> 'Episode'
           AND EXISTS (SELECT 1 FROM items WHERE items.id = playbacks.item_id AND items.type <> playbacks.item_type);

         -- Jellystat keeps the series' name where an episode's should be; the library knows the episode's.
         UPDATE playbacks SET item_name = (SELECT name FROM items WHERE items.id = playbacks.item_id)
         WHERE source <> 'live' AND item_type = 'Episode' AND item_name = series_name
           AND EXISTS (SELECT 1 FROM items WHERE items.id = playbacks.item_id AND items.name <> '' AND items.name <> playbacks.item_name);",
    )?;
    let relinked = crate::relink::relink_orphans(conn, crate::state::Settings::load(conn)?.merge_window_s)?;
    // New titles may be what Sonarr, Radarr or a request were waiting for.
    crate::pipeline::link(conn)?;
    // …and what somebody put on their watchlist before it was here.
    crate::watchlist::resolve(conn)?;
    Ok(relinked.moved_to)
}

/// The libraries Jellyfin lists; `Some(known)` when the read is refused (`whole_set_vanished`).
pub(crate) fn store_libraries(c: &mut Connection, lib_rows: &[Value], shrink_ok: bool, started: i64) -> Result<Option<i64>> {
    let tx = c.transaction()?;
    for l in lib_rows {
        tx.execute(
            "INSERT INTO libraries(id, name, collection_type, image_tag, removed, updated_at) VALUES (?1, ?2, ?3, ?4, 0, ?5)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, collection_type = excluded.collection_type,
                image_tag = excluded.image_tag, removed = 0, updated_at = excluded.updated_at",
            params![l["id"].as_str(), l["name"].as_str(), l["collection_type"].as_str(), l["image_tag"].as_str(), started],
        )?;
    }
    // The same guard as items, at the level above: a Jellyfin that lists no libraries where
    // FinStats knows several is a broken read, not an emptied server.
    let current: i64 = tx.query_row("SELECT COUNT(*) FROM libraries WHERE removed = 0", [], |r| r.get(0))?;
    if !shrink_ok && whole_set_vanished(lib_rows.len(), current) {
        tx.rollback()?;
        return Ok(Some(current));
    }
    tx.execute("UPDATE libraries SET removed = 1 WHERE updated_at < ?1", [started])?;
    // A library that is gone is never read again, so nothing else would ever say its titles are gone too.
    // Reversible like any removal: a library that comes back is read, and its titles with it.
    tx.execute("UPDATE items SET removed = 1 WHERE removed = 0 AND library_id IN (SELECT id FROM libraries WHERE removed = 1)", [])?;
    tx.commit()?;
    Ok(None)
}

/// When something a read begun at `started` brings is stored, `passed` seconds in by the clock: never before the read,
/// since what is older than it is what it did not see, and a clock set back meanwhile made that all of it.
fn stamp(started: i64, passed: i64) -> i64 {
    started.saturating_add(passed.max(0))
}

/// One page of a library's titles, stored in one transaction under the stamp of the read begun at `started`: how
/// many of them could be stored (an entry without an `Id` is none).
fn store_page(c: &mut Connection, library_id: &str, items: &[Value], started: i64) -> Result<usize> {
    let now = stamp(started, db::now() - started);
    let tx = c.transaction()?;
    let mut stored = 0usize;
    for it in items {
        stored += usize::from(upsert_item(&tx, library_id, it, now)?);
    }
    tx.commit()?;
    Ok(stored)
}

/// What reading one library came to: how many titles it has, or why nothing of it could be believed.
enum Read {
    Whole(usize),
    Refused(String),
}

/// One library of a library read, the `n`th of `lib_count`: its titles, their cast and crew, and what of it is gone.
async fn read_library(app: &App, jf: &Jellyfin, (lib_id, lib_name): (String, String), (n, lib_count): (usize, usize), started: i64) -> Result<Read> {
    const ID: &str = "sync_libraries";
    // How many of this library's items the read actually saw. The guard below rests on it, so it
    // is named for what it means and never reused: a second cursor called `start` for the
    // cast-and-crew pass used to shadow it, and the guard then compared a library's *shows*
    // against its *items*: on a television library, a handful against thousands, so every read
    // looked like a gutted library and halted the install.
    let mut seen = Pages::new(PAGE);
    // What of it could be stored: the guard's count. `seen` is the page cursor, and an answer whose
    // items FinStats cannot read (no `Id`) is a full page that stored nothing.
    let mut stored = 0usize;
    let mut total = 0usize;
    loop {
        let (items, reported) = jf.items_page(&lib_id, seen.at(), PAGE).await?;
        if seen.at() == 0 {
            total = reported;
        }
        // The library read may stop at a page that brings nothing new: it asks by id, below, after any title its
        // pages did not bring.
        let page = seen.took(items.iter().filter_map(|it| it["Id"].as_str()).map(crate::ids::from_first), items.len());
        if matches!(page, Page::Empty | Page::Repeated) {
            break;
        }
        let lib = lib_id.clone();
        stored += app
            .db
            .call(move |c| store_page(c, &lib, &items, started))
            .await?;
        let read = seen.at();
        let within = if total > 0 { read as f64 / total as f64 } else { 1.0 };
        app.tasks.update(
            ID,
            crate::i18n::t("server.sync.items_read", &[("library", (&lib_name).into()), ("done", read.into()), ("total", total.max(read).into())]),
            Some((n as f64 + within.min(1.0)) / lib_count.max(1) as f64),
        );
        if page == Page::Last {
            break;
        }
    }
    // Cast and crew, for films and shows only. A failure here never fails the library read.
    let mut people_at = Pages::new(PAGE);
    loop {
        let items = match jf.people_page(&lib_id, people_at.at(), PAGE).await {
            Ok(items) => items,
            Err(e) => {
                tracing::warn!("reading cast and crew of {} failed: {e:#}", crate::collector::for_log(&lib_name));
                break;
            }
        };
        let page = people_at.took(items.iter().filter_map(|it| it["Id"].as_str()).map(crate::ids::from_first), items.len());
        if matches!(page, Page::Empty | Page::Repeated) {
            break;
        }
        app.tasks.update(ID, crate::i18n::t("server.sync.cast_and_crew", &[("library", (&lib_name).into())]), None);
        app.db
            .call(move |c| {
                let tx = c.transaction()?;
                for it in &items {
                    store_people(&tx, it)?;
                }
                tx.commit()?;
                Ok(())
            })
            .await?;
        if page == Page::Last {
            break;
        }
    }

    // What the pages did not bring is asked after by id: Jellyfin pages by position, so a title deleted from
    // earlier in the order mid-read moves every later one up, and the one at the next page's edge is never sent.
    // Called removed, it left every page, and as an orphan its plays could be moved onto another copy of it.
    let lib = lib_id.clone();
    let unseen: Vec<String> = app
        .db
        .call(move |c| {
            let mut stmt = c.prepare("SELECT id FROM items WHERE library_id = ?1 AND updated_at < ?2 AND removed = 0")?;
            let ids = stmt.query_map(params![lib, started], |r| r.get(0))?.collect::<Result<_, _>>()?;
            Ok(ids)
        })
        .await?;
    for ids in unseen.chunks(CONFIRM_BY) {
        let items = jf.items_by_ids(&lib_id, ids).await?;
        let lib = lib_id.clone();
        stored += app
            .db
            .call(move |c| store_page(c, &lib, &items, started))
            .await?;
    }

    // Only after a library was read completely is "not seen" proof of removal, and only if the
    // read is trustworthy. `stored` is how many of this library's items the read above could
    // store, the titles asked after by id included; if that is a fraction of what FinStats holds,
    // the read is broken, not the library empty. Refuse, keep the data, and halt so the operator
    // can look (`trustworthy_removal`).
    let lib = lib_id.clone();
    let shrink_ok = allow_shrink();
    let refused = app
        .db
        .call(move |c| {
            let current = held_by_reads(c, &lib)?;
            if !shrink_ok && !trustworthy_removal(stored, current) {
                return Ok(Some(current));
            }
            c.execute("UPDATE items SET removed = 1 WHERE library_id = ?1 AND updated_at < ?2 AND removed = 0", params![lib, started])?;
            Ok(None)
        })
        .await?;
    if let Some(current) = refused {
        let msg = crate::i18n::t("server.sync.items_refused", &[("count", stored.into()), ("library", (&lib_name).into()), ("current", current.into()), ("missing", (current - stored as i64).into())]);
        return Ok(Read::Refused(msg));
    }
    Ok(Read::Whole(seen.at()))
}

async fn sync_libraries(app: &App, jf: &Jellyfin) -> Result<String> {
    const ID: &str = "sync_libraries";
    app.tasks.update(ID, crate::i18n::t("server.sync.fetching_libraries", &[]), None);
    let started = db::now();
    let folders = jf.virtual_folders().await?;

    let mut libraries: Vec<(String, String)> = vec![];
    let lib_rows: Vec<Value> = folders
        .iter()
        .filter(|f| !SKIPPED_COLLECTIONS.contains(&f["CollectionType"].as_str().unwrap_or("")))
        .filter_map(|f| {
            let id = crate::ids::from_first(f["ItemId"].as_str()?);
            let name = f["Name"].as_str().unwrap_or("Library").to_string();
            libraries.push((id.clone(), name.clone()));
            Some(json!({ "id": id, "name": name, "collection_type": f["CollectionType"], "image_tag": f["PrimaryImageItemId"] }))
        })
        .collect();

    let seen_libs = lib_rows.len();
    let shrink_ok = allow_shrink();
    let refused = app.db.call(move |c| store_libraries(c, &lib_rows, shrink_ok, started)).await?;
    if let Some(current) = refused {
        let msg = crate::i18n::t("server.sync.libraries_refused", &[("count", seen_libs.into()), ("current", current.into())]);
        app.request_halt(msg.clone());
        return Err(anyhow!(msg));
    }

    let mut total_items = 0usize;
    let lib_count = libraries.len();
    let mut failed: Vec<String> = vec![];
    for (n, (lib_id, lib_name)) in libraries.into_iter().enumerate() {
        match read_library(app, jf, (lib_id, lib_name.clone()), (n, lib_count), started).await {
            Ok(Read::Whole(titles)) => total_items += titles,
            Ok(Read::Refused(msg)) => {
                app.request_halt(msg.clone());
                return Err(anyhow!(msg));
            }
            // One library Jellyfin cannot list is that one's failure: the others are read, and nothing of it is removed.
            Err(e) => failed.push(crate::i18n::t("server.sync.not_read", &[("name", lib_name.into()), ("error", format!("{e:#}").into())])),
        }
    }

    app.tasks.update(ID, crate::i18n::t("server.sync.linking", &[]), Some(1.0));
    let window = app.settings().group_window_s;
    let whole = failed.is_empty();
    app.db
        .call(move |c| {
            // Re-linked plays keep their times, so nothing else would look at the titles they moved onto again.
            for title in backfill_playbacks(c)? {
                crate::groups::detect(c, window, Some(&title))?;
            }
            // Library health is worked out here, never on a request; what it finds never fails the read.
            if let Err(e) = crate::health::recompute(c, db::now()) {
                tracing::warn!("working out library health failed: {e:#}");
            }
            // So is Capacity: what is added to the disks is what this read just stored.
            if let Err(e) = crate::capacity::recompute(c, db::now()) {
                tracing::warn!("working out capacity failed: {e:#}");
            }
            match whole {
                true => db::set_setting(c, "library_synced_at", &started.to_string()),
                false => Ok(()),
            }
        })
        .await?;
    // Collections only group what is already read; one that cannot be read never fails the library read.
    if let Err(e) = read_collections(app, jf).await {
        tracing::warn!("reading Jellyfin's collections failed: {e:#}");
    }
    // What this read brought is hidden from whoever something hides titles from, until Jellyfin lists it for them.
    read_visible(app, jf, false).await;
    if !whole {
        return Err(anyhow!(failed.join(" ")));
    }
    Ok(crate::i18n::t("server.sync.libraries_read", &[("items", total_items.into()), ("count", lib_count.into())]))
}

/// How far back each look reaches past the last one: the two clocks may differ a little, and an item saved while
/// the last look was being answered must not fall between the two.
const CHANGES_OVERLAP_S: i64 = 600;
/// People asked for in one page: ids and tags only, so a page this big is small.
const PEOPLE_PAGE: usize = 1000;

/// Where the next look for changes starts: from the last look, else from the last library read (which read
/// everything), with the overlap. `None` before the library was ever read, because that read will bring everything.
fn changes_from(last_look: Option<i64>, library_read: Option<i64>) -> Option<i64> {
    let from = last_look.max(library_read)?;
    Some(from - CHANGES_OVERLAP_S)
}

/// One page of what Jellyfin saved in a library since the last look, stored as the library read stores an item
/// (names, overviews, genres, ratings, file details, pictures), and cast and crew for films and shows. Returns how
/// many titles were stored. Nothing is ever marked removed here: that takes a whole library read.
pub fn store_changes(c: &Connection, library_id: &str, items: &[Value], now: i64) -> Result<usize> {
    let mut stored = 0;
    for it in items {
        if !upsert_item(c, library_id, it, now)? {
            continue;
        }
        stored += 1;
        // As the library read keeps them: the cast of films and shows (`people_page`), never of every episode.
        if matches!(it["Type"].as_str(), Some("Movie" | "Series")) {
            store_people(c, it)?;
        }
    }
    Ok(stored)
}

/// Where the look at people starts: where the look at titles does, once every person has been read (`portraits_read`).
/// Until then (the first look after 2.0.4 added portrait tags) every person is read once, since a portrait replaced
/// before the last look would otherwise wait for the next library read. It is a mark of a *finished* read, not "some
/// tag is known": a look that read a few people must not stand in for one that read them all.
fn people_from(from: i64, portraits_known: bool) -> i64 {
    if portraits_known { from } else { 0 }
}

/// The portraits of people Jellyfin saved since the last look, written onto every title they are in. Returns how many
/// people's portraits changed; a person FinStats does not know is passed over.
pub fn store_portraits(c: &Connection, people: &[Value]) -> Result<usize> {
    let mut stmt = c.prepare_cached(
        "UPDATE item_people SET image_tag = ?2, has_image = ?3 WHERE person_id = ?1 AND (image_tag IS NOT ?2 OR has_image != ?3)",
    )?;
    let mut changed = 0;
    for p in people {
        let Some(id) = p["Id"].as_str().map(crate::ids::from_first) else { continue };
        let tag = opt_str(&p["ImageTags"]["Primary"]);
        let has = tag.is_some();
        changed += usize::from(stmt.execute(params![id, tag, has])? > 0);
    }
    Ok(changed)
}

/// Everything Jellyfin changed since the last look (an edited title, a new poster, the cast refreshed), library by
/// library, without waiting for a library scan: editing metadata in Jellyfin starts none.
async fn sync_changes(app: &App, jf: &Jellyfin) -> Result<String> {
    const ID: &str = "sync_changes";
    let started = db::now();
    let (from, libraries) = app
        .db
        .call(|c| {
            let at = |key: &str| -> Result<Option<i64>> { Ok(db::get_setting(c, key)?.and_then(|v| v.parse().ok())) };
            let from = changes_from(at("changes_checked_at")?, at("library_synced_at")?);
            let mut stmt = c.prepare("SELECT id, name FROM libraries WHERE removed = 0 ORDER BY name")?;
            let libraries = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
            Ok((from, libraries))
        })
        .await?;
    let Some(from) = from else { return Ok(crate::i18n::t("server.sync.waiting_for_library_read", &[])) };
    let mut changed = 0usize;
    for (lib_id, lib_name) in libraries {
        let mut looked = Pages::new(PAGE);
        loop {
            let items = jf.changed_page(&lib_id, from, looked.at(), PAGE).await?;
            let page = looked.took(items.iter().filter_map(|it| it["Id"].as_str()).map(crate::ids::from_first), items.len());
            if matches!(page, Page::Empty | Page::Repeated) {
                break;
            }
            let lib = lib_id.clone();
            changed += app
                .db
                .call(move |c| {
                    let tx = c.transaction()?;
                    let n = store_changes(&tx, &lib, &items, db::now())?;
                    tx.commit()?;
                    Ok(n)
                })
                .await?;
            if page == Page::Last {
                break;
            }
            app.tasks.update(ID, crate::i18n::t("server.sync.changed_items", &[("library", (&lib_name).into()), ("count", looked.at().into())]), None);
        }
    }
    // People are in no library, and a replaced portrait re-saves the person and nothing else. After a scan Jellyfin
    // has re-saved thousands of them, so this pages through ids and tags only.
    let known = app.db.call(|c| Ok(db::get_setting(c, "portraits_read")?.is_some())).await?;
    let since = people_from(from, known);
    let mut portraits = 0usize;
    let mut looked = Pages::new(PEOPLE_PAGE);
    loop {
        let people = jf.changed_people_page(since, looked.at(), PEOPLE_PAGE).await?;
        let page = looked.took(people.iter().filter_map(|it| it["Id"].as_str()).map(crate::ids::from_first), people.len());
        if matches!(page, Page::Empty | Page::Repeated) {
            break;
        }
        portraits += app.db.call(move |c| {
            let tx = c.transaction()?;
            let n = store_portraits(&tx, &people)?;
            tx.commit()?;
            Ok(n)
        }).await?;
        if page == Page::Last {
            break;
        }
        app.tasks.update(ID, crate::i18n::t("server.sync.people_looked_at", &[("count", looked.at().into())]), None);
    }
    let window = app.settings().group_window_s;
    app.db
        .call(move |c| {
            // A title that arrived since the library read may be one a renamed file became: the same tail as a read.
            for title in backfill_playbacks(c)? {
                crate::groups::detect(c, window, Some(&title))?;
            }
            // An edited title can end a finding or start one, as a library read can.
            if let Err(e) = crate::health::after_changes(c, db::now()) {
                tracing::warn!("working out library health failed: {e:#}");
            }
            if !known {
                db::set_setting(c, "portraits_read", &started.to_string())?;
            }
            db::set_setting(c, "changes_checked_at", &started.to_string())
        })
        .await?;
    // A title edited or arrived since the last read may have a new rating or tags: what Jellyfin lists changes with it.
    if changed > 0 {
        read_visible(app, jf, false).await;
    }
    Ok(changes_said(changed, portraits))
}

/// "3 titles and 1 portrait changed".
fn changes_said(titles: usize, portraits: usize) -> String {
    let t = |key: &str, args: &[(&str, crate::i18n::Arg)]| crate::i18n::t(&format!("server.sync.{key}"), args);
    match (titles, portraits) {
        (0, 0) => t("nothing_changed", &[]),
        (n, 0) => t("titles_changed", &[("count", n.into())]),
        (0, n) => t("portraits_changed", &[("count", n.into())]),
        (n, p) => t("titles_and_portraits_changed", &[("titles", t("titles", &[("count", n.into())]).into()), ("portraits", t("portraits", &[("count", p.into())]).into())]),
    }
}

// ---------------------------------------------------------------- server activity log

/// Whether to read another page of the activity log, `got` entries having come in the last and `read` in all. Only the
/// very first read is capped (the log of an old server can be enormous); every later one reads all that is new, since the
/// log answers newest first and whatever is left unread is never read.
fn read_more_events(first: bool, got: usize, read: usize) -> bool {
    got == PAGE && !(first && read >= 20_000)
}

/// Where the next read of the activity log starts: its newest row that is not in the future. One dated years ahead (a
/// restored backup, a server whose clock ran ahead) would otherwise stop every read after it.
///
/// A read that did not finish is begun again where it began (`EVENTS_BEGUN`): the newest entries are kept first, so its
/// newest row says nothing of what is missing under it.
fn events_from(c: &Connection, now: i64) -> Result<Option<i64>> {
    if let Some(begun) = db::get_setting(c, EVENTS_BEGUN)? {
        return Ok(begun.parse().ok());
    }
    Ok(c.query_row("SELECT MAX(date) FROM server_events WHERE date <= ?1", [now], |r| r.get(0))?)
}

/// The setting that holds where the read of the activity log under way began (empty: from the beginning), until it ends.
const EVENTS_BEGUN: &str = "events_read_from";

/// The number an entry goes by here when Jellyfin has given its own to another: it counts from one again once it is
/// installed anew or put back from its backup. Below zero, where Jellyfin's never are, and the same at every read.
fn second_id(id: i64, date: i64) -> i64 {
    -1 - (date.clamp(0, u32::MAX.into()) << 20 | id & 0xf_ffff)
}

async fn sync_events(app: &App, jf: &Jellyfin) -> Result<String> {
    const ID: &str = "sync_events";
    app.tasks.update(ID, crate::i18n::t("server.sync.fetching_activity", &[]), None);
    let newest: Option<i64> = app
        .db
        .call(|c| {
            let from = events_from(c, crate::db::now())?;
            db::set_setting(c, EVENTS_BEGUN, &from.map(|d| d.to_string()).unwrap_or_default())?;
            Ok(from)
        })
        .await?;
    let min_date = newest
        .and_then(|t| crate::dates::iso(t - 60));

    let mut pages = Pages::new(PAGE);
    let mut added = 0usize;
    loop {
        let (entries, total) = jf.activity_log(pages.at(), PAGE, min_date.as_deref()).await?;
        let got = entries.len();
        if matches!(pages.took(entries.iter().filter_map(|it| it["Id"].as_i64()).map(|id| id.to_string()), got), Page::Empty | Page::Repeated) {
            break;
        }
        added += app
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                let mut n = 0;
                {
                    let mut stmt = tx.prepare(
                        "INSERT OR IGNORE INTO server_events(id, date, name, overview, short_overview, type, severity, user_id, item_id, remote_ip)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    )?;
                    for e in &entries {
                        let (Some(id), Some(date)) = (e["Id"].as_i64(), e["Date"].as_str().and_then(parse_ts)) else { continue };
                        let user = e["UserId"].as_str().map(crate::ids::from_first).filter(|u| crate::ids::bare(u).chars().any(|ch| ch != '0'));
                        let held: Option<i64> = tx.prepare_cached("SELECT date FROM server_events WHERE id = ?1")?.query_row([id], |r| r.get(0)).map(Some).or_else(|e| if matches!(e, crate::db::rusqlite::Error::QueryReturnedNoRows) { Ok(None) } else { Err(e) })?;
                        let id = if held.is_some_and(|d| d != date) { second_id(id, date) } else { id };
                        n += stmt.execute(params![
                            id,
                            date,
                            e["Name"].as_str().unwrap_or(""),
                            opt_str(&e["Overview"]),
                            opt_str(&e["ShortOverview"]),
                            opt_str(&e["Type"]),
                            opt_str(&e["Severity"]),
                            user,
                            e["ItemId"].as_str().map(crate::ids::from_first),
                            e["ShortOverview"].as_str().and_then(crate::security::event_ip).unwrap_or_default(),
                        ])?;
                    }
                }
                tx.commit()?;
                Ok(n)
            })
            .await?;
        let start = pages.at();
        app.tasks.update(ID, crate::i18n::t("server.sync.entries_read", &[("done", start.into()), ("total", total.max(start).into())]), Some(start as f64 / total.max(start) as f64));
        // Its own rule for going on, not the page's: only the very first read is capped.
        if !read_more_events(newest.is_none(), got, start) {
            break;
        }
    }
    app.db.call(|c| Ok(c.execute("DELETE FROM settings WHERE key = ?1", [EVENTS_BEGUN])?)).await?;
    Ok(crate::i18n::t("server.sync.new_entries", &[("count", added.into())]))
}

// ---------------------------------------------------------------- server details & devices

fn folder(label: &str, kind: &str, f: &Value) -> Option<Value> {
    let (free, used) = (f["FreeSpace"].as_i64()?, f["UsedSpace"].as_i64()?);
    (free >= 0 && used >= 0 && free.checked_add(used).is_some_and(|t| t > 0)).then(|| json!({ "label": label, "path": f["Path"], "free_bytes": free, "used_bytes": used, "kind": kind, "device": f["DeviceId"] }))
}

/// The library's folders and Jellyfin's own, as the Server page lists them.
fn storage_of(st: &Value) -> Vec<Value> {
    let mut storage: Vec<Value> = vec![];
    for lib in st["Libraries"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let name = lib["Name"].as_str().unwrap_or("Library");
        storage.extend(lib["Folders"].as_array().map(Vec::as_slice).unwrap_or_default().iter().filter_map(|f| folder(name, "library", f)));
    }
    for (key, label) in [("ProgramDataFolder", "Program data"), ("CacheFolder", "Cache"), ("TranscodingTempFolder", "Transcodes"), ("InternalMetadataFolder", "Metadata"), ("LogFolder", "Logs")] {
        storage.extend(folder(label, "system", &st[key]));
    }
    storage
}

/// What the Server page shows of Jellyfin. A part that could not be read this time (`None`) keeps what `previous`
/// had: read as empty, one timed-out request emptied a list until the next read. A part that answered empty is empty.
fn server_snapshot(info: &Value, storage: Option<Vec<Value>>, plugins: Option<&[Value]>, tasks: Option<&[Value]>, previous: Option<&Value>, now: i64) -> Value {
    let kept = |part: &str| previous.and_then(|p| p.get(part)).filter(|v| v.is_array()).cloned().unwrap_or_else(|| json!([]));
    let plugins = plugins.map(|all| all.iter().map(|p| json!({ "name": p["Name"], "version": p["Version"], "status": p["Status"], "description": p["Description"] })).collect::<Vec<_>>());
    let tasks = tasks.map(|all| {
        all.iter()
            .map(|t| {
                let last = &t["LastExecutionResult"];
                let (start, end) = (last["StartTimeUtc"].as_str().and_then(parse_ts), last["EndTimeUtc"].as_str().and_then(parse_ts));
                // The shortest interval it runs at: what Capacity weighs a scan's length against.
                let interval_s = t["Triggers"].as_array().map(Vec::as_slice).unwrap_or_default().iter()
                    .filter(|tr| tr["Type"].as_str() == Some("IntervalTrigger"))
                    .filter_map(|tr| tr["IntervalTicks"].as_i64().map(|ticks| ticks / 10_000_000).filter(|s| *s > 0))
                    .min();
                json!({
                    "name": t["Name"], "key": t["Key"], "category": t["Category"], "state": t["State"],
                    "last_result": last["Status"], "last_run_at": end.or(start),
                    "last_duration_s": start.zip(end).map(|(s, e)| (e - s).max(0)), "interval_s": interval_s,
                })
            })
            .collect::<Vec<_>>()
    });
    json!({
        "fetched_at": now,
        "info": {
            "server_name": info["ServerName"], "version": info["Version"],
            "operating_system": opt_str(&info["OperatingSystemDisplayName"]).or_else(|| opt_str(&info["OperatingSystem"])),
            "architecture": info["SystemArchitecture"],
            "has_update_available": info["HasUpdateAvailable"].as_bool().unwrap_or(false),
            "has_pending_restart": info["HasPendingRestart"].as_bool().unwrap_or(false),
            "transcoding_temp_path": info["TranscodingTempPath"], "cache_path": info["CachePath"],
            "program_data_path": info["ProgramDataPath"], "log_path": info["LogPath"],
            "encoder_location": info["EncoderLocation"],
        },
        "storage": storage.map_or_else(|| kept("storage"), Value::from),
        "plugins": plugins.map_or_else(|| kept("plugins"), Value::from),
        "scheduled_tasks": tasks.map_or_else(|| kept("scheduled_tasks"), Value::from),
    })
}

async fn sync_server(app: &App, jf: &Jellyfin) -> Result<String> {
    const ID: &str = "sync_server";
    app.tasks.update(ID, crate::i18n::t("server.sync.reading_server", &[]), None);
    let info = jf.system_info().await?;
    // Each of these may fail on its own, and what could not be read keeps the last reading (`server_snapshot`).
    let unread = |what: &str, e: &anyhow::Error| tracing::warn!("could not read Jellyfin's {what}; keeping the last reading: {e:#}");
    let storage = jf.storage().await.map(|st| storage_of(&st));
    if storage.is_none() {
        tracing::warn!("could not read Jellyfin's storage; keeping the last reading");
    }
    let plugins = jf.plugins().await.inspect_err(|e| unread("plugins", e)).ok();
    let tasks = jf.scheduled_tasks().await.inspect_err(|e| unread("scheduled tasks", e)).ok();
    if let Some(tasks) = &tasks {
        crate::jobs::observe(app, tasks);
    }
    app.tasks.update(ID, crate::i18n::t("server.sync.reading_devices", &[]), Some(0.6));
    let devices = jf.devices().await.unwrap_or_default();
    let previous: Option<Value> = app.db.call(|c| Ok(db::get_setting(c, "server_info")?.and_then(|raw| serde_json::from_str(&raw).ok()))).await?;
    let plugin_count = plugins.as_ref().map(Vec::len);
    let snapshot = server_snapshot(&info, storage, plugins.as_deref(), tasks.as_deref(), previous.as_ref(), db::now());
    // What was kept, not what was listed: a device nobody signed in on has no one to belong to and is not stored.
    let device_count = devices.iter().filter(|d| d["Id"].is_string() && d["LastUserId"].is_string()).count();
    app.db
        .call(move |c| {
            let now = db::now();
            let tx = c.transaction()?;
            db::set_setting(&tx, "server_info", &snapshot.to_string())?;
            {
                let mut stmt = tx.prepare(
                    "INSERT INTO devices(device_id, user_id, device_name, client, app_version, last_user_name, first_seen, last_seen)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
                     ON CONFLICT(device_id, user_id) DO UPDATE SET device_name = excluded.device_name, client = excluded.client,
                        app_version = excluded.app_version, last_user_name = excluded.last_user_name,
                        last_seen = MAX(devices.last_seen, excluded.last_seen)",
                )?;
                for d in &devices {
                    let (Some(id), Some(user)) = (d["Id"].as_str(), d["LastUserId"].as_str()) else { continue };
                    stmt.execute(params![
                        id,
                        crate::ids::from_first(user),
                        opt_str(&d["CustomName"]).or_else(|| opt_str(&d["Name"])),
                        opt_str(&d["AppName"]),
                        opt_str(&d["AppVersion"]),
                        opt_str(&d["LastUserName"]),
                        d["DateLastActivity"].as_str().and_then(parse_ts).unwrap_or(now),
                    ])?;
                }
            }
            tx.commit()?;
            // Capacity reads the disks and the scan's schedule just stored; what it finds never fails the read.
            if let Err(e) = crate::capacity::recompute(c, now) {
                tracing::warn!("working out capacity failed: {e:#}");
            }
            Ok(())
        })
        .await?;
    Ok(match plugin_count {
        Some(n) => crate::i18n::t("server.sync.server_read", &[("count", device_count.into()), ("plugins", n.into())]),
        None => crate::i18n::t("server.sync.server_read_without_plugins", &[("count", device_count.into())]),
    })
}

// ---------------------------------------------------------------- collections

/// Jellyfin's collections (box sets) and the titles in each, replacing what was held: what Jellyfin lists now is all
/// there is. Read after the libraries, so a collection's films are titles FinStats knows; one it does not is kept as an
/// id all the same and simply matches nothing.
pub(crate) fn store_collections(c: &mut Connection, sets: &[(String, String, Vec<String>)], now: i64) -> Result<usize> {
    let tx = c.transaction()?;
    tx.execute_batch("DELETE FROM collection_items; DELETE FROM collections;")?;
    {
        let mut set = tx.prepare("INSERT OR REPLACE INTO collections(id, name, updated_at) VALUES (?1, ?2, ?3)")?;
        let mut member = tx.prepare("INSERT OR IGNORE INTO collection_items(collection_id, item_id) VALUES (?1, ?2)")?;
        for (id, name, items) in sets {
            set.execute(params![crate::ids::from_first(id), name, now])?;
            for it in items {
                member.execute(params![crate::ids::from_first(id), crate::ids::from_first(it)])?;
            }
        }
    }
    tx.commit()?;
    Ok(sets.len())
}

/// Every collection with its titles, read as an administrator sees them (Jellyfin lists a box set's titles only for a
/// person). A collection that cannot be read is passed over; none read at all leaves what was held as it was.
async fn read_collections(app: &App, jf: &Jellyfin) -> Result<usize> {
    let admin: Option<String> = app
        .db
        .call(|c| Ok(c.query_row("SELECT id FROM users WHERE is_admin = 1 AND removed = 0 AND is_disabled = 0 ORDER BY id LIMIT 1", [], |r| r.get(0)).optional()?))
        .await?;
    let Some(admin) = admin else { return Ok(0) };
    // Jellyfin is asked with its own id for them.
    let admin = crate::ids::bare(&admin).to_string();
    let mut sets = vec![];
    for (id, name) in jf.collections(&admin).await? {
        if let Ok(items) = jf.collection_items(&admin, &id).await {
            sets.push((id, name, items));
        }
    }
    let now = db::now();
    app.db.call(move |c| store_collections(c, &sets, now)).await
}

// ---------------------------------------------------------------- per-user played & favourite flags

/// Jellyfin remembers what each user has finished or favourited, including everything from
/// before FinStats existed. That is what makes "never watched" trustworthy.
/// One person's played and favourite flags, replaced by what the read returned, unless the read is no
/// basis for that (`trustworthy_removal`): then nothing is changed and the count FinStats holds is answered.
pub(crate) fn store_user_items(c: &mut Connection, uid: &str, rows: &[Value], shrink_ok: bool) -> Result<Option<i64>> {
    let seen = rows.iter().filter_map(|it| it["Id"].as_str()).map(crate::ids::from_first).collect::<std::collections::HashSet<_>>().len();
    let tx = c.transaction()?;
    // Flags on titles the library read has marked removed went with their library, so they are not what a read lost.
    let current: i64 = tx.query_row(
        "SELECT COUNT(*) FROM user_items ui WHERE ui.user_id = ?1 AND NOT EXISTS (SELECT 1 FROM items i WHERE i.id = ui.item_id AND i.removed = 1)",
        [uid],
        |r| r.get(0),
    )?;
    if !shrink_ok && !trustworthy_removal(seen, current) {
        return Ok(Some(current));
    }
    tx.execute("DELETE FROM user_items WHERE user_id = ?1", [uid])?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO user_items(user_id, item_id, played, is_favorite, play_count, last_played_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(user_id, item_id) DO UPDATE SET played = MAX(played, excluded.played), is_favorite = MAX(is_favorite, excluded.is_favorite)",
        )?;
        for it in rows {
            let Some(id) = it["Id"].as_str() else { continue };
            let ud = &it["UserData"];
            stmt.execute(params![
                uid,
                crate::ids::from_first(id),
                ud["Played"].as_bool().unwrap_or(false),
                ud["IsFavorite"].as_bool().unwrap_or(false),
                ud["PlayCount"].as_i64().unwrap_or(0),
                ud["LastPlayedDate"].as_str().and_then(parse_ts),
            ])?;
        }
    }
    tx.commit()?;
    Ok(None)
}

async fn sync_userdata(app: &App, jf: &Jellyfin) -> Result<String> {
    const ID: &str = "sync_userdata";
    let users: Vec<(String, String)> = app
        .db
        .call(|c| {
            let mut stmt = c.prepare("SELECT id, name FROM users WHERE removed = 0 ORDER BY name")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            Ok(rows)
        })
        .await?;
    let mut total = 0usize;
    let mut refused: Vec<String> = vec![];
    let count = users.len().max(1);
    'people: for (n, (user_id, name)) in users.into_iter().enumerate() {
        app.tasks.update(ID, crate::i18n::t("server.sync.reading_watched", &[("name", (&name).into())]), Some(n as f64 / count as f64));
        let mut rows: Vec<Value> = vec![];
        let mut repeated = false;
        'filters: for (filter, types) in [("IsPlayed", "Movie,Episode"), ("IsFavorite", "Movie,Series,Episode")] {
            let mut pages = Pages::new(USER_ITEMS_PAGE);
            loop {
                let page = match jf.user_items_page(&user_id, filter, types, pages.at(), USER_ITEMS_PAGE).await {
                    Ok(page) => page,
                    // One person Jellyfin cannot answer for (deleted a moment ago) is nobody else's: theirs are kept as they were.
                    Err(e) => {
                        refused.push(crate::i18n::t("server.sync.not_read", &[("name", (&name).into()), ("error", format!("{e:#}").into())]));
                        continue 'people;
                    }
                };
                match pages.took(page.iter().filter_map(|it| it["Id"].as_str()).map(crate::ids::from_first), page.len()) {
                    // The same page again is a broken read: their flags are kept as they were, not replaced by part of them.
                    Page::Repeated => {
                        repeated = true;
                        break 'filters;
                    }
                    Page::Empty => break,
                    Page::Last => {
                        rows.extend(page);
                        break;
                    }
                    Page::More => rows.extend(page),
                }
            }
        }
        let seen = rows.iter().filter(|it| it["Id"].is_string()).count();
        if repeated {
            let msg = crate::i18n::t("server.sync.userdata_repeated", &[("name", (&name).into())]);
            tracing::warn!("{msg}");
            refused.push(msg);
            continue;
        }
        total += rows.len();
        let uid = user_id.clone();
        let shrink_ok = allow_shrink();
        // Refused, the flags are kept and the job fails, but FinStats does not stop: they are read again in full next time,
        // so nothing is lost by waiting, and narrowing somebody's libraries in Jellyfin reads exactly like a broken read.
        if let Some(current) = app.db.call(move |c| store_user_items(c, &uid, &rows, shrink_ok)).await? {
            let msg = crate::i18n::t("server.sync.userdata_refused", &[("count", seen.into()), ("name", (&name).into()), ("current", current.into())]);
            tracing::warn!("{msg}");
            refused.push(msg);
        }
    }
    if !refused.is_empty() {
        return Err(anyhow!(refused.join(" ")));
    }
    Ok(crate::i18n::t("server.sync.userdata_read", &[("count", total.into())]))
}

#[cfg(test)]
mod tests {
    fn ids(v: &[&str]) -> impl Iterator<Item = String> {
        v.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter()
    }

    #[test]
    fn paging_tracks_all_ids_and_allows_partial_overlap() {
        let mut pages = Pages::new(2);
        assert_eq!(pages.took(ids(&["a", "b"]), 2), Page::More);
        assert_eq!(pages.took(ids(&["b", "c"]), 2), Page::More, "one new id is enough to go on");
        assert_eq!(pages.at(), 4);
        assert_eq!(pages.took(ids(&["c", "a", "b"]), 3), Page::Repeated);
        assert_eq!(pages.took(ids(&[]), 0), Page::Empty);
        assert_eq!(pages.at(), 4, "a page that is not taken moves nothing");
        assert_eq!(pages.took(ids(&["d"]), 1), Page::Last, "a short page that brought something is the last one");
        assert_eq!(pages.at(), 5);
    }

    /// A read whose every page is kept as the whole (the titles Jellyfin lets somebody see, their played and favourite
    /// flags) fails on a page that brings nothing new, rather than stop there and store part of it as all of it. Only an
    /// empty page is the end.
    #[test]
    fn a_page_that_brings_nothing_new_is_a_broken_read_and_an_empty_one_the_end() {
        let mut pages = Pages::new(2);
        assert_eq!(pages.took(ids(&["a", "b"]), 2), Page::More);
        assert_eq!(pages.took(ids(&["a", "b"]), 2), Page::Repeated, "the same page again");
        assert_eq!(pages.took(ids(&[]), 0), Page::Empty, "an empty page is the end, not a broken read");
        assert_eq!(pages.took(ids(&[]), 3), Page::Repeated, "a full page of nothing readable");
    }

    #[test]
    fn paging_ignoring_start_index_stops_after_second_full_page() {
        let mut pages = Pages::new(PAGE);
        let mut calls = 0;
        // Stub ignores the requested offset and always returns a full page.
        let mut page = |_start| { calls += 1; vec!["a".to_string(); PAGE] };
        loop {
            let ids = page(pages.at());
            if pages.took(ids.into_iter(), PAGE) != Page::More { break; }
        }
        assert_eq!((calls, pages.at()), (2, PAGE));
    }

    /// A read of the activity log goes on to the end of what is new. The cap was meant for the very first backfill but held
    /// at every read, and the log answers newest first: more than 20,000 failed sign-ins between two reads pushed a real
    /// sign-in from abroad out of what was read, for good, and no alert was raised for it.
    #[test]
    fn a_flood_between_two_reads_of_the_activity_log_hides_nothing() {
        assert!(read_more_events(false, PAGE, 20_000));
        assert!(read_more_events(false, PAGE, 400_000));
        assert!(!read_more_events(false, PAGE - 1, 400_000), "the last page");
        // The first read of an old server's whole log stops somewhere.
        assert!(!read_more_events(true, PAGE, 20_000));
        assert!(read_more_events(true, PAGE, 19_500));
    }

    use super::*;

    /// A pretend Jellyfin: `answer` says what each address (path and query) gives, or a status alone.
    async fn pretend(answer: impl Fn(&str) -> std::result::Result<Value, u16> + Clone + Send + Sync + 'static) -> Jellyfin {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = axum::Router::new().fallback(move |uri: axum::http::Uri| {
            let answer = answer.clone();
            async move {
                match answer(&uri.to_string()) {
                    Ok(v) => axum::response::IntoResponse::into_response(axum::Json(v)),
                    Err(code) => axum::response::IntoResponse::into_response(axum::http::StatusCode::from_u16(code).unwrap()),
                }
            }
        });
        tokio::spawn(async move { axum::serve(listener, router).await });
        Jellyfin::new(crate::jellyfin::http_client(), &format!("http://{addr}"), Some("key".into()), "test")
    }

    fn entry(id: i64, date: i64) -> Value {
        json!({ "Id": id, "Date": crate::dates::iso(date), "Name": format!("entry {id}"), "Type": "AuthenticationFailed" })
    }

    /// The activity log answers newest first, and what was read is kept page by page: a read that failed at the second
    /// page left everything older than the first out for good, as the next began at the newest entry held.
    #[tokio::test]
    async fn an_activity_log_read_that_fails_part_way_is_begun_again_where_it_began() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static BROKEN: AtomicBool = AtomicBool::new(true);
        let now = db::now();
        let jf = pretend(move |at| {
            let of = |key: &str| at.split(['?', '&']).find_map(|p| p.strip_prefix(key).map(str::to_string));
            let start: i64 = of("startIndex=").unwrap().parse().unwrap();
            if start > 0 && BROKEN.load(Ordering::SeqCst) {
                return Err(500);
            }
            let from = of("minDate=").map_or(0, |d| parse_ts(&d.replace("%3A", ":")).unwrap());
            let all: Vec<Value> = (0..600i64).map(|n| (600 - n, now - 1000 - n * 60)).filter(|(_, date)| *date >= from).map(|(id, date)| entry(id, date)).collect();
            let page: Vec<Value> = all.iter().skip(start as usize).take(PAGE).cloned().collect();
            Ok(json!({ "Items": page, "TotalRecordCount": all.len() }))
        })
        .await;
        let app = crate::state::test_app();
        let held = || app.db.call(|c| Ok(c.query_row("SELECT COUNT(*) FROM server_events", [], |r| r.get::<_, i64>(0))?));
        assert!(sync_events(&app, &jf).await.is_err());
        assert_eq!(held().await.unwrap(), PAGE as i64);
        BROKEN.store(false, Ordering::SeqCst);
        sync_events(&app, &jf).await.unwrap();
        assert_eq!(held().await.unwrap(), 600, "what the failed read did not reach is gone for good");
        let from = app.db.call(|c| events_from(c, db::now())).await.unwrap();
        assert_eq!(from, Some(now - 1000), "a whole read is begun after, not again from the start");
    }

    /// Jellyfin numbers its entries from one, and again from one once it is installed anew or put back from its own
    /// backup: the new entries had the numbers of old ones and were dropped, failed sign-ins among them.
    #[tokio::test]
    async fn entries_of_a_jellyfin_that_counts_from_the_start_again_are_kept() {
        let now = db::now();
        let jf = pretend(move |_| Ok(json!({ "Items": [entry(5, now - 10), entry(4, now - 20)], "TotalRecordCount": 2 }))).await;
        let app = crate::state::test_app();
        app.db.call(move |c| Ok(c.execute("INSERT INTO server_events(id, date, name) VALUES (5, ?1, 'before'), (4, ?2, 'entry 4')", [now - 90_000, now - 20])?)).await.unwrap();
        for read in 1..=2 {
            sync_events(&app, &jf).await.unwrap();
            let names: Vec<String> = app.db.call(|c| Ok(c.prepare("SELECT name FROM server_events ORDER BY date")?.query_map([], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?)).await.unwrap();
            assert_eq!(names, ["before", "entry 4", "entry 5"], "read {read}");
        }
    }

    /// One library Jellyfin cannot list, or one person it cannot answer for, is that one's failure: those after it are
    /// read, nothing of it is removed, and the job says what failed.
    #[tokio::test]
    async fn one_library_or_person_jellyfin_cannot_answer_for_stops_nobody_else() {
        let jf = pretend(|at| {
            if at.starts_with("/Library/VirtualFolders") {
                return Ok(json!([{ "ItemId": "a", "Name": "Broken", "CollectionType": "movies" }, { "ItemId": "b", "Name": "Films", "CollectionType": "movies" }]));
            }
            if at.contains("arentId=a") || at.contains("serId=u1") {
                return Err(500);
            }
            let id = if at.contains("serId=u2") { "seen" } else { "f1" };
            Ok(json!({ "Items": [{ "Id": id, "Type": "Movie", "Name": "Big Buck Bunny", "UserData": { "Played": true } }], "TotalRecordCount": 1 }))
        })
        .await;
        let app = crate::state::test_app();
        app.db
            .call(|c| Ok(c.execute_batch("INSERT INTO libraries(id, name, updated_at) VALUES ('1:a', 'Broken', 0); INSERT INTO items(id, library_id, type, name, updated_at) VALUES ('1:old', '1:a', 'Movie', 'Sintel', 0); INSERT INTO users(id, name, updated_at) VALUES ('1:u1', 'alice', 0), ('1:u2', 'bob', 0);")?))
            .await
            .unwrap();
        let said = sync_libraries(&app, &jf).await.expect_err("a library was not read").to_string();
        assert!(said.contains("Broken") && !said.contains("Films"), "{said}");
        let one = |sql: &'static str| app.db.call(move |c| Ok(c.query_row(sql, [], |r| r.get::<_, i64>(0))?));
        assert_eq!(one("SELECT COUNT(*) FROM items WHERE id = '1:f1' AND removed = 0").await.unwrap(), 1, "the library after it was not read");
        assert_eq!(one("SELECT removed FROM items WHERE id = '1:old'").await.unwrap(), 0, "a title of the library that could not be read was removed");
        assert_eq!(one("SELECT COUNT(*) FROM settings WHERE key = 'library_synced_at'").await.unwrap(), 0, "part of a read passed for a whole one");
        let said = sync_userdata(&app, &jf).await.expect_err("a person was not read").to_string();
        assert!(said.contains("alice") && !said.contains("bob"), "{said}");
        assert_eq!(one("SELECT COUNT(*) FROM user_items WHERE user_id = '1:u2'").await.unwrap(), 1, "the person after them was not read");
    }

    /// What a read stores is never older than the read, whatever the clock does meanwhile: set back an hour, every title
    /// just read was older than the read's start, and so not seen by it, and the whole library was marked removed.
    #[test]
    fn what_a_read_stores_is_never_older_than_the_read() {
        assert_eq!(stamp(1000, 5), 1005);
        assert_eq!(stamp(1000, -3600), 1000);
        // And a page is stored so: a read begun an hour ahead of the clock, which is the clock set back an hour since.
        let mut c = crate::db::test_conn();
        let started = db::now() + 3600;
        let page = [json!({ "Id": "m1", "Name": "Big Buck Bunny", "Type": "Movie" }), json!({ "Name": "no id" }), json!({ "Id": "m2", "Name": "Sintel", "Type": "Movie" })];
        assert_eq!(store_page(&mut c, "films", &page, started).unwrap(), 2, "what could be stored is what is counted");
        let unseen: i64 = c.query_row("SELECT COUNT(*) FROM items WHERE library_id = 'films' AND updated_at < ?1", [started], |r| r.get(0)).unwrap();
        let held: i64 = c.query_row("SELECT COUNT(*) FROM items WHERE library_id = 'films'", [], |r| r.get(0)).unwrap();
        assert_eq!((held, unseen), (2, 0));
    }

    /// A disk Jellyfin says is fuller than any number holds is no disk: added unchecked, `FreeSpace = i64::MAX` panicked
    /// in a release build, and the server read failed at every run.
    #[test]
    fn a_disk_bigger_than_any_number_is_no_disk() {
        assert!(folder("Films", "library", &json!({ "FreeSpace": i64::MAX, "UsedSpace": 10 })).is_none());
        assert!(folder("Films", "library", &json!({ "FreeSpace": 5, "UsedSpace": 10 })).is_some());
    }

    /// The activity log is read from its newest row on. One row dated in years to come (a restored backup, or a server
    /// whose clock ran ahead) stopped every read after it: no sign-in, failed or foreign, was ever seen again.
    #[test]
    fn a_row_from_the_future_does_not_stop_the_activity_log() {
        let db = crate::db::Db::open_in_memory().unwrap();
        let c = db.conn().unwrap();
        assert_eq!(events_from(&c, 2_000_000_000).unwrap(), None);
        c.execute_batch("INSERT INTO server_events(id, date, name) VALUES (1, 1999999000, 'a sign-in'), (2, 4102444800, 'from the future')").unwrap();
        assert_eq!(events_from(&c, 2_000_000_000).unwrap(), Some(1_999_999_000));
    }

    /// A part of the server's details that could not be read this time keeps what the last read found. Read as
    /// empty, one timed-out request emptied the plugin, task or storage list on the Server page until the next read.
    #[test]
    fn a_part_of_the_server_details_that_could_not_be_read_keeps_the_last_reading() {
        let info = json!({ "ServerName": "Jellyfin", "Version": "10.11.0" });
        let before = server_snapshot(
            &info,
            Some(vec![json!({ "name": "Movies", "kind": "library" })]),
            Some(&[json!({ "Name": "Playback Reporting", "Version": "16.0" })]),
            Some(&[json!({ "Name": "Scan Media Library", "Category": "Library", "State": "Idle" })]),
            None,
            100,
        );
        let after = server_snapshot(&info, None, None, None, Some(&before), 200);
        assert_eq!(after["fetched_at"], 200);
        for part in ["storage", "plugins", "scheduled_tasks"] {
            assert_eq!(after[part], before[part], "{part} kept");
            assert_eq!(after[part].as_array().map(Vec::len), Some(1), "{part}");
        }
        let fresh = server_snapshot(&info, Some(vec![]), Some(&[]), Some(&[]), Some(&before), 300);
        assert_eq!((fresh["storage"].clone(), fresh["plugins"].clone()), (json!([]), json!([])), "a read that answered empty is empty");
        assert_eq!(server_snapshot(&info, None, None, None, None, 1)["plugins"], json!([]), "nothing to keep: empty");
    }

    /// Capacity asks how often Jellyfin scans its library: the task's key (a name is in the server's language) and the
    /// shortest interval it runs at are kept with the rest; a time of day or a start-up is no interval.
    #[test]
    fn a_scheduled_task_keeps_its_key_and_its_shortest_interval() {
        let hour = 3_600 * 10_000_000i64;
        let task = |key: &str, triggers: Value| json!({ "Name": "Medienbibliothek scannen", "Key": key, "State": "Idle", "Triggers": triggers });
        let snap = server_snapshot(&json!({}), None, None, Some(&[
            task("RefreshLibrary", json!([{ "Type": "IntervalTrigger", "IntervalTicks": 12 * hour }, { "Type": "IntervalTrigger", "IntervalTicks": hour }, { "Type": "StartupTrigger" }])),
            task("CleanTranscode", json!([{ "Type": "DailyTrigger", "TimeOfDayTicks": hour }])),
            json!({ "Name": "Old server", "State": "Idle" }),
        ]), None, 1);
        let t = &snap["scheduled_tasks"];
        assert_eq!((t[0]["key"].as_str(), t[0]["interval_s"].as_i64()), (Some("RefreshLibrary"), Some(3_600)));
        assert_eq!((t[1]["key"].as_str(), t[1]["interval_s"].as_i64()), (Some("CleanTranscode"), None), "a time of day is no interval");
        assert_eq!((t[2]["key"].clone(), t[2]["interval_s"].clone()), (Value::Null, Value::Null), "a server that names no key");
    }

    /// Capacity tells two disks apart by the device Jellyfin names (10.11), where the free space alone could be equal.
    #[test]
    fn a_storage_folder_keeps_the_device_it_is_on() {
        let st = json!({ "Libraries": [{ "Name": "Films", "Folders": [{ "Path": "/media/films", "FreeSpace": 10, "UsedSpace": 90, "DeviceId": "sda1" },
                                                                        { "Path": "/media/more", "FreeSpace": 10, "UsedSpace": 90 }] }] });
        let s = storage_of(&st);
        assert_eq!((s[0]["device"].clone(), s[1]["device"].clone()), (json!("sda1"), Value::Null));
    }

    #[test]
    fn the_first_look_at_people_reads_everybody_once() {
        assert_eq!(people_from(10_000, true), 10_000);
        assert_eq!(people_from(10_000, false), 0, "no portrait's tag known yet: every person, once");
    }

    #[test]
    fn a_portrait_replaced_in_jellyfin_reaches_every_title_the_person_is_in() {
        let c = crate::db::test_conn();
        for movie in ["m1", "m2"] {
            store_people(&c, &json!({ "Id": movie, "People": [{ "Id": "p1", "Name": "alice", "Type": "Actor", "PrimaryImageTag": "old" }] })).unwrap();
        }
        let tags = |c: &Connection| c.prepare("SELECT DISTINCT image_tag FROM item_people WHERE person_id = '1:p1'").unwrap()
            .query_map([], |r| r.get::<_, Option<String>>(0)).unwrap().map(Result::unwrap).collect::<Vec<_>>();
        assert_eq!(tags(&c), [Some("old".to_string())], "the library read keeps the portrait's tag");
        let answer = [json!({ "Id": "P1", "Type": "Person", "ImageTags": { "Primary": "new" } }), json!({ "Id": "p9", "ImageTags": { "Primary": "x" } })];
        assert_eq!(store_portraits(&c, &answer).unwrap(), 1, "one person FinStats knows");
        assert_eq!(tags(&c), [Some("new".to_string())], "on every title");
        assert_eq!(store_portraits(&c, &answer).unwrap(), 0, "the same answer twice changes nothing");
        store_portraits(&c, &[json!({ "Id": "p1", "ImageTags": {} })]).unwrap();
        let has: i64 = c.query_row("SELECT MAX(has_image) FROM item_people WHERE person_id = '1:p1'", [], |r| r.get(0)).unwrap();
        assert_eq!((tags(&c), has), (vec![None], 0), "a portrait removed in Jellyfin");
    }

    #[test]
    fn the_first_look_for_changes_starts_where_the_last_library_read_did() {
        assert_eq!(changes_from(None, None), None, "the library read will bring everything");
        assert_eq!(changes_from(None, Some(10_000)), Some(10_000 - CHANGES_OVERLAP_S));
        assert_eq!(changes_from(Some(20_000), Some(10_000)), Some(20_000 - CHANGES_OVERLAP_S));
        // A library read after the last look read everything again.
        assert_eq!(changes_from(Some(10_000), Some(20_000)), Some(20_000 - CHANGES_OVERLAP_S));
    }

    #[test]
    fn a_title_edited_in_jellyfin_is_stored_with_its_cast_and_nothing_is_removed() {
        let c = crate::db::test_conn();
        upsert_item(&c, "films", &json!({ "Id": "m1", "Name": "Big Buck Bunny", "Type": "Movie", "Overview": "old", "ImageTags": { "Primary": "p-old" } }), 100).unwrap();
        upsert_item(&c, "films", &json!({ "Id": "m2", "Name": "Sintel", "Type": "Movie" }), 100).unwrap();
        store_people(&c, &json!({ "Id": "m1", "People": [{ "Id": "a1", "Name": "alice", "Type": "Actor" }] })).unwrap();
        let answer = [
            json!({ "Id": "M1", "Name": "Big Buck Bunny (Director's Cut)", "Type": "Movie", "Overview": "new", "ImageTags": { "Primary": "p-new" },
                    "People": [{ "Id": "b2", "Name": "bob", "Type": "Director" }] }),
            json!({ "Id": "e1", "Name": "Pilot", "Type": "Episode", "People": [{ "Id": "c3", "Name": "carol", "Type": "Actor" }] }),
        ];
        assert_eq!(store_changes(&c, "films", &answer, 200).unwrap(), 2);
        let (name, overview, tag): (String, String, String) =
            c.query_row("SELECT name, overview, image_tag FROM items WHERE id = '1:m1'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!((name.as_str(), overview.as_str(), tag.as_str()), ("Big Buck Bunny (Director's Cut)", "new", "p-new"));
        let people: Vec<String> = c.prepare("SELECT name FROM item_people WHERE item_id = '1:m1'").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(people, ["bob"], "the cast is Jellyfin's current one");
        let episode_people: i64 = c.query_row("SELECT COUNT(*) FROM item_people WHERE item_id = '1:e1'", [], |r| r.get(0)).unwrap();
        assert_eq!(episode_people, 0, "cast and crew are kept for films and shows only, as the library read keeps them");
        let library: String = c.query_row("SELECT library_id FROM items WHERE id = '1:e1'", [], |r| r.get(0)).unwrap();
        assert_eq!(library, "films", "a title that arrived since the read is stored under its library");
        let removed: i64 = c.query_row("SELECT removed FROM items WHERE id = '1:m2'", [], |r| r.get(0)).unwrap();
        assert_eq!(removed, 0, "a title the look did not return is not gone: only a whole library read can say that");
    }

    /// A read that does not say whether somebody is disabled (a Jellyfin that changed shape under an upgrade) keeps them
    /// out rather than letting them in: it read as "not disabled", and enabled again everybody Jellyfin had disabled.
    #[test]
    fn a_user_whose_read_does_not_say_they_may_sign_in_is_kept_out() {
        let mut c = crate::db::test_conn();
        let users = [
            json!({ "Id": "a1", "Name": "alice", "Policy": { "IsAdministrator": true, "IsDisabled": false } }),
            json!({ "Id": "b2", "Name": "bob", "Policy": { "IsAdministrator": false } }),
            json!({ "Id": "c3", "Name": "carol" }),
        ];
        store_users(&mut c, &users, false, 100).unwrap();
        let disabled = |id: &str| c.query_row("SELECT is_disabled FROM users WHERE id = ?1", [id], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!((disabled("1:a1"), disabled("1:b2"), disabled("1:c3")), (0, 1, 1));
    }

    #[test]
    fn a_user_missing_from_the_read_is_removed_even_by_a_read_in_the_same_second() {
        let mut c = crate::db::test_conn();
        let user = |id: &str, name: &str| json!({ "Id": id, "Name": name, "Policy": { "IsAdministrator": false, "IsDisabled": false } });
        let removed = |c: &Connection, id: &str| c.query_row("SELECT removed FROM users WHERE id = ?1", [id], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(store_users(&mut c, &[user("a1", "alice"), user("b2", "bob")], false, 100).unwrap(), None);
        // bob is deleted in Jellyfin and the next read lands in the same second as the last: comparing
        // whole-second timestamps, bob's row looked as fresh as alice's and was never marked removed.
        assert_eq!(store_users(&mut c, &[user("a1", "alice")], false, 100).unwrap(), None);
        assert_eq!((removed(&c, "1:a1"), removed(&c, "1:b2")), (0, 1), "the read did not say bob is gone");
        store_users(&mut c, &[user("a1", "alice"), user("b2", "bob")], false, 101).unwrap();
        assert_eq!(removed(&c, "1:b2"), 0, "back in Jellyfin, back in FinStats");
        assert_eq!(store_users(&mut c, &[], false, 102).unwrap(), Some(2), "an empty read is refused, not everybody removed");
        assert_eq!(removed(&c, "1:a1"), 0);
        // A Jellyfin that changed shape under an upgrade answers everybody, in keys FinStats cannot read:
        // that is an empty read too, not everybody deleted.
        let reshaped = [json!({ "id": "a1", "name": "alice" }), json!({ "id": "b2", "name": "bob" })];
        assert_eq!(store_users(&mut c, &reshaped, false, 103).unwrap(), Some(2), "nobody readable is refused like nobody at all");
        assert_eq!((removed(&c, "1:a1"), removed(&c, "1:b2")), (0, 0));
    }

    /// What Jellyfin lets each person see is read with them: a person kept out of a library in Jellyfin is kept out of it
    /// here, and a read that drops their policy opens nothing.
    #[test]
    fn the_users_read_keeps_what_jellyfin_lets_each_person_see() {
        let mut c = crate::db::test_conn();
        c.execute_batch("INSERT INTO items(id, library_id, type, name, removed, updated_at) VALUES ('1:bbb', '1:films', 'Movie', 'Big Buck Bunny', 0, 0), ('1:late', '1:adult', 'Movie', 'Elephants Dream', 0, 0);").unwrap();
        let kept_out = json!({ "Id": "B2", "Name": "bob", "Policy": { "IsAdministrator": false, "IsDisabled": false, "EnableAllFolders": false, "EnabledFolders": ["FILMS"] } });
        store_users(&mut c, &[kept_out], false, 100).unwrap();
        let bob = crate::access::Access::of(&c, "1:b2", false).unwrap();
        assert!(bob.may_see_item(&c, "1:bbb").unwrap() && !bob.may_see_item(&c, "1:late").unwrap());
        store_users(&mut c, &[json!({ "Id": "B2", "Name": "bob" })], false, 101).unwrap();
        assert!(!crate::access::Access::of(&c, "1:b2", false).unwrap().may_see_item(&c, "1:bbb").unwrap(), "a policy that cannot be read opens nothing");
    }

    /// A person's played and favourite flags are replaced by each read, so an empty or reshaped read
    /// cleared every one of them until the next read: refused like the library's and the users' guards.
    #[test]
    fn a_read_of_somebodys_flags_that_comes_back_empty_keeps_them() {
        let mut c = crate::db::test_conn();
        let played = |id: String| json!({ "Id": id, "UserData": { "Played": true, "PlayCount": 1 } });
        let flags = |c: &Connection| c.query_row("SELECT COUNT(*) FROM user_items WHERE user_id = 'a1'", [], |r| r.get::<_, i64>(0)).unwrap();
        let many: Vec<Value> = (0..300).map(|n| played(format!("m{n}"))).collect();
        assert_eq!(store_user_items(&mut c, "a1", &many, false).unwrap(), None);
        assert_eq!(flags(&c), 300);
        assert_eq!(store_user_items(&mut c, "a1", &[], false).unwrap(), Some(300), "an empty read is refused");
        let reshaped: Vec<Value> = (0..300).map(|n| json!({ "id": format!("m{n}") })).collect();
        assert_eq!(store_user_items(&mut c, "a1", &reshaped, false).unwrap(), Some(300), "nothing readable is an empty read");
        assert_eq!(flags(&c), 300, "the flags are kept");
        assert_eq!(store_user_items(&mut c, "a1", &many[..10], false).unwrap(), None, "ordinary churn applies");
        assert_eq!(flags(&c), 10);
        assert_eq!(store_user_items(&mut c, "a1", &[], false).unwrap(), None, "a handful going is a handful going");
        assert_eq!(flags(&c), 0);
        store_user_items(&mut c, "a1", &many, false).unwrap();
        assert_eq!(store_user_items(&mut c, "a1", &[], true).unwrap(), None, "FINSTATS_ALLOW_LIBRARY_SHRINK waves it through");
        assert_eq!(flags(&c), 0);
    }

    /// A library deleted in Jellyfin takes a person's flags on it along: 1,500 played episodes going at once is the
    /// library read's business (it has marked them removed), not a broken read of the flags, which halted FinStats.
    #[test]
    fn flags_on_titles_the_library_lost_are_not_a_shrink() {
        let mut c = crate::db::test_conn();
        let played = |id: String| json!({ "Id": id, "UserData": { "Played": true, "PlayCount": 1 } });
        let all: Vec<Value> = (0..1550).map(|n| played(format!("e{n}"))).collect();
        assert_eq!(store_user_items(&mut c, "a1", &all, false).unwrap(), None);
        // The shows library goes: its 1,500 episodes are marked removed; the 50 films elsewhere stay.
        c.execute_batch("WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 1499)
                         INSERT INTO items(id, type, name, removed, updated_at) SELECT '1:e' || i, 'Episode', 'Pilot', 1, 0 FROM n;").unwrap();
        assert_eq!(store_user_items(&mut c, "a1", &all[1500..], false).unwrap(), None, "the read was right: those titles are gone");
        // A read that loses titles still in the library is refused as before.
        assert_eq!(store_user_items(&mut c, "a1", &all, false).unwrap(), None);
        c.execute("UPDATE items SET removed = 0", []).unwrap();
        assert_eq!(store_user_items(&mut c, "a1", &all[1500..], false).unwrap(), Some(1550));
    }

    /// A title's original-language name is kept beside Jellyfin's, so a history that knew it only by that name finds it.
    #[test]
    fn a_title_keeps_its_original_name() {
        let c = crate::db::test_conn();
        let original = |c: &Connection| -> Option<String> { c.query_row("SELECT original_title FROM items WHERE id = '1:s1'", [], |r| r.get(0)).unwrap() };
        upsert_item(&c, "shows", &json!({ "Id": "s1", "Name": "Squid Game", "OriginalTitle": "오징어 게임", "Type": "Series" }), 100).unwrap();
        assert_eq!(original(&c).as_deref(), Some("오징어 게임"));
        upsert_item(&c, "shows", &json!({ "Id": "s1", "Name": "Squid Game", "OriginalTitle": " ", "Type": "Series" }), 200).unwrap();
        assert_eq!(original(&c), None, "a read that says none says none");
    }

    /// A title keeps the genres and studios one could have: every page about genres unpacks every title's.
    #[test]
    fn a_title_keeps_no_more_genres_and_studios_than_one_could_have() {
        let c = crate::db::test_conn();
        let many: Vec<String> = (0..5000).map(|n| format!("Genre {n}")).collect();
        let studios: Vec<Value> = (0..5000).map(|n| json!({ "Name": format!("Studio {n}") })).collect();
        upsert_item(&c, "films", &json!({ "Id": "f", "Name": "Sintel", "Type": "Movie", "Genres": many, "Studios": studios }), 100).unwrap();
        upsert_item(&c, "films", &json!({ "Id": "g", "Name": "Tears of Steel", "Type": "Movie", "Genres": ["Drama", "Sci-Fi"], "Studios": [{ "Name": "Blender" }] }), 100).unwrap();
        let held = |id: &str| c.query_row("SELECT json_array_length(genres), json_array_length(studios) FROM items WHERE id = ?1", [id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).unwrap();
        assert_eq!((held("1:f"), held("1:g")), ((32, 32), (2, 1)));
    }

    /// The language a title was made in (Jellyfin 12) is kept as one code, and a server that does not say leaves none.
    #[test]
    fn a_title_keeps_the_language_it_was_made_in() {
        let c = crate::db::test_conn();
        let made_in = |c: &Connection| -> Option<String> { c.query_row("SELECT original_language FROM items WHERE id = '1:s1'", [], |r| r.get(0)).unwrap() };
        upsert_item(&c, "shows", &json!({ "Id": "s1", "Name": "Squid Game", "OriginalLanguage": "ko", "Type": "Series" }), 100).unwrap();
        assert_eq!(made_in(&c).as_deref(), Some("kor"));
        upsert_item(&c, "shows", &json!({ "Id": "s1", "Name": "Squid Game", "Type": "Series" }), 200).unwrap();
        assert_eq!(made_in(&c), None);
    }

    /// One file can hold two episodes ("S01E01-E02"): Jellyfin numbers it 1 and says where it ends, and without the end
    /// every such file reads as a missing episode beside it.
    #[test]
    fn an_episode_keeps_where_its_file_ends() {
        let c = crate::db::test_conn();
        let end = |c: &Connection| -> Option<i64> { c.query_row("SELECT index_number_end FROM items WHERE id = '1:e1'", [], |r| r.get(0)).unwrap() };
        upsert_item(&c, "shows", &json!({ "Id": "e1", "Name": "Pilot", "Type": "Episode", "IndexNumber": 1, "IndexNumberEnd": 2 }), 100).unwrap();
        assert_eq!(end(&c), Some(2));
        upsert_item(&c, "shows", &json!({ "Id": "e1", "Name": "Pilot", "Type": "Episode", "IndexNumber": 1 }), 200).unwrap();
        assert_eq!(end(&c), None, "a file split in two is one episode again");
    }

    /// Jellyfin keeps these numbers as an `int32`, never below zero: anything else in its answer is no number, or Library
    /// health counted every number between it and the next episode, at every library read for good.
    #[test]
    fn an_episode_number_no_jellyfin_keeps_is_no_number() {
        let c = crate::db::test_conn();
        upsert_item(&c, "shows", &json!({ "Id": "e1", "Name": "Pilot", "Type": "Episode", "IndexNumber": i64::MIN, "ParentIndexNumber": 1i64 << 40, "IndexNumberEnd": -2 }), 100).unwrap();
        let numbers: (Option<i64>, Option<i64>, Option<i64>) =
            c.query_row("SELECT index_number, parent_index_number, index_number_end FROM items WHERE id = '1:e1'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(numbers, (None, None, None));
        upsert_item(&c, "shows", &json!({ "Id": "e1", "Name": "Pilot", "Type": "Episode", "IndexNumber": 0, "ParentIndexNumber": 2024, "IndexNumberEnd": 20240315 }), 200).unwrap();
        let numbers: (Option<i64>, Option<i64>, Option<i64>) =
            c.query_row("SELECT index_number, parent_index_number, index_number_end FROM items WHERE id = '1:e1'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(numbers, (Some(0), Some(2024), Some(20240315)), "a season by year and an episode by date are real numbers");
    }

    /// The library guard counts what a read stored, and an item without an id stores nothing: a page of
    /// items in keys FinStats cannot read must count as an empty read, not a full one.
    #[test]
    fn an_item_finstats_cannot_read_is_not_counted_as_read() {
        let c = crate::db::test_conn();
        assert!(upsert_item(&c, "lib1", &json!({ "Id": "m1", "Name": "Big Buck Bunny", "Type": "Movie" }), 100).unwrap());
        assert!(!upsert_item(&c, "lib1", &json!({ "id": "m2", "name": "Sintel", "type": "Movie" }), 100).unwrap());
    }

    /// What Jellyfin lists as a collection now is all there is, kept under the first server.
    #[test]
    fn collections_are_replaced_by_what_jellyfin_lists_now() {
        let mut c = crate::db::test_conn();
        let set = |id: &str, name: &str, items: &[&str]| (id.to_string(), name.to_string(), items.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        store_collections(&mut c, &[set("AAAA-1", "Pratfall Collection", &["F-1", "F-2", "F-3"]), set("bb", "Gone", &["x"])], 100).unwrap();
        let members = |c: &Connection| -> Vec<(String, String)> {
            c.prepare("SELECT collection_id, item_id FROM collection_items ORDER BY 1, 2").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
        };
        assert_eq!(members(&c).len(), 4);
        assert!(members(&c).contains(&("1:aaaa1".to_string(), "1:f1".to_string())), "ids as FinStats keeps them: {:?}", members(&c));
        store_collections(&mut c, &[set("aaaa1", "Pratfall Collection", &["f1", "f2"])], 200).unwrap();
        assert_eq!(members(&c), [("1:aaaa1".to_string(), "1:f1".to_string()), ("1:aaaa1".to_string(), "1:f2".to_string())]);
        let sets: i64 = c.query_row("SELECT COUNT(*) FROM collections", [], |r| r.get(0)).unwrap();
        assert_eq!(sets, 1);
    }

    /// Items are marked removed library by library, as each is read; a library Jellyfin no longer lists is
    /// never read again, so its titles have to go with it, or they stay in search, on the shelf and in
    /// the totals for ever, and their plays are never re-linked to where the files went.
    #[test]
    fn the_titles_of_a_library_deleted_in_jellyfin_go_with_it() {
        let mut c = crate::db::test_conn();
        let lib = |id: &str, name: &str| json!({ "id": id, "name": name, "collection_type": "movies" });
        assert_eq!(store_libraries(&mut c, &[lib("films", "Films"), lib("old", "Old films")], false, 100).unwrap(), None);
        for (item, library) in [("m1", "films"), ("m2", "old")] {
            upsert_item(&c, library, &json!({ "Id": item, "Name": item, "Type": "Movie" }), 100).unwrap();
        }
        assert_eq!(store_libraries(&mut c, &[lib("films", "Films")], false, 200).unwrap(), None);
        let removed = |id: &str| c.query_row("SELECT removed FROM items WHERE id = ?1", [id], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!((removed("1:m1"), removed("1:m2")), (0, 1));
    }

    /// Jellystat keeps the series' name where an episode's should be (`NowPlayingItemName`); the library knows
    /// the episode's. A play FinStats recorded itself was named by the session and is left alone.
    #[test]
    fn an_imported_episode_play_is_called_what_the_library_calls_the_episode() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO items(id, type, name, series_id, updated_at) VALUES ('s1', 'Series', 'Big Buck Bunny', NULL, 1), ('e1', 'Episode', 'The Big Meadow', 's1', 1);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, series_name, started_at, ended_at, duration_s) VALUES
               ('jellystat', 'u1', 'alice', 'e1', 'Big Buck Bunny', 'Episode', 's1', 'Big Buck Bunny', 100, 700, 600),
               ('live',      'u1', 'alice', 'e1', 'Big Buck Bunny', 'Episode', 's1', 'Big Buck Bunny', 900, 1500, 600);",
        )
        .unwrap();
        backfill_playbacks(&c).unwrap();
        let names: Vec<(String, String)> = c.prepare("SELECT source, item_name FROM playbacks ORDER BY id").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(names, [("jellystat".to_string(), "The Big Meadow".to_string()), ("live".to_string(), "Big Buck Bunny".to_string())]);
    }

    #[test]
    fn re_linking_a_renamed_item_does_not_leave_the_same_evening_twice() {
        let c = crate::db::test_conn();
        // The track was re-added in Jellyfin, so it has a new id: `old-id` is gone and `new-id` is
        // what is there now. A Jellystat import was linked to it long ago; a Streamystats import of
        // the same evening still carries the old id, so nothing matched it when it was written.
        c.execute_batch(
            "INSERT INTO items(id, type, name, runtime_s, removed, updated_at) VALUES
                ('new-id', 'Audio', 'A track', 210, 0, 0),
                ('old-id', 'Audio', 'A track', 210, 1, 0);
             INSERT INTO playbacks(id, source, source_id, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
                (1, 'jellystat',    'js:1', 'u1', 'alice', 'new-id', 'A track', 'Audio', 100, 310, 210),
                (2, 'streamystats', 'ss:1', 'u1', 'alice', 'old-id', 'A track', 'Audio', 100, 310, 210);",
        )
        .unwrap();
        // Re-linked onto the item that is really there, which the library read then regroups: moved plays keep their
        // times, so nothing else would look at that title again.
        assert_eq!(backfill_playbacks(&c).unwrap(), ["new-id"]);
        // …and not counted twice.
        let rows: Vec<(i64, String, String)> = c
            .prepare("SELECT id, source, item_id FROM playbacks ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(rows, [(1, "jellystat".to_string(), "new-id".to_string())]);
    }

    #[test]
    fn a_library_read_tells_imported_plays_what_they_were_watching() {
        let c = crate::db::test_conn();
        // History imported before FinStats had ever read the library: one tracker guessed the type
        // wrong, another could not tell at all, and neither knew which episode this was.
        c.execute_batch(
            "INSERT INTO items(id, type, name, runtime_s, parent_index_number, index_number, updated_at) VALUES
                ('i1', 'Audio', 'Big Buck Bunny', 210, NULL, NULL, 0),
                ('e1', 'Episode', 'The Big Meadow', 1500, 2, 5, 0);
             -- Days apart on purpose: these are four separate viewings, not one evening seen by
             -- several trackers, which `drop_relinked_duplicates` would rightly take apart.
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
                ('streamystats', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Unknown', 100, 400, 300),
                ('jellystat', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 100000, 100300, 300),
                ('streamystats', 'u1', 'alice', 'e1', 'The Big Meadow', 'Episode', 200000, 201500, 1500),
                ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 300000, 300300, 300);",
        )
        .unwrap();
        backfill_playbacks(&c).unwrap();
        let ty = |start: i64| -> String { c.query_row("SELECT item_type FROM playbacks WHERE started_at = ?1", [start], |r| r.get(0)).unwrap() };
        assert_eq!(ty(100), "Audio");
        assert_eq!(ty(100000), "Audio");
        // A play FinStats watched itself was typed by the session at the time; that stands.
        assert_eq!(ty(300000), "Movie");
        // And the episode now knows which one it is.
        let se: (i64, i64) = c.query_row("SELECT season_number, episode_number FROM playbacks WHERE item_id = 'e1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(se, (2, 5));
    }

    /// The backfill runs at every library read, hourly look, import and restore, and nearly always finds nothing to say:
    /// a play whose title the library does not hold (an orphan, a stand-in for a Plex title) is then not written again
    /// each time, only looked at.
    #[test]
    fn backfill_writes_nothing_when_nothing_can_be_filled() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO items(id, type, name, library_id, runtime_s, parent_index_number, index_number, updated_at) VALUES
                ('known', 'Movie', 'Big Buck Bunny', NULL, NULL, NULL, NULL, 1),
                ('e-known', 'Episode', 'The Big Meadow', NULL, NULL, NULL, NULL, 1);
             INSERT INTO playbacks(source, source_id, user_id, user_name, item_id, item_name, item_type, series_id, season_number, started_at, ended_at, duration_s) VALUES
                ('jellystat', 'js:1', 'u1', 'alice', 'gone', 'Sintel', 'Movie', NULL, NULL, 100, 400, 300),
                ('tautulli', 't:1', 'u1', 'alice', 'plex:41', 'Elephants Dream', 'Movie', NULL, NULL, 100000, 100300, 300),
                ('jellystat', 'js:2', 'u1', 'alice', 'e-gone', 'The Orchard', 'Episode', 's-gone', 3, 200000, 200300, 300),
                ('jellystat', 'js:3', 'u1', 'alice', 'known', 'Big Buck Bunny', 'Movie', NULL, NULL, 300000, 300300, 300),
                ('jellystat', 'js:4', 'u1', 'alice', 'e-known', 'The Big Meadow', 'Episode', NULL, 2, 400000, 400300, 300);",
        )
        .unwrap();
        backfill_playbacks(&c).unwrap();
        let before = c.total_changes();
        backfill_playbacks(&c).unwrap();
        assert_eq!(c.total_changes() - before, 0, "plays the library can tell nothing were written again");
    }

    /// An episode play that knows its season and not its episode keeps the season when the library has no number for
    /// it (the title is not there, or is there without one): the season was set to nothing, and with it the mark a
    /// stand-in is told apart by.
    #[test]
    fn an_episode_play_keeps_its_season_when_the_library_cannot_say() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO items(id, type, name, parent_index_number, index_number, updated_at) VALUES
                ('e-half', 'Episode', 'The Big Meadow', NULL, 4, 1),
                ('e-season', 'Episode', 'The Orchard', 6, NULL, 1);
             INSERT INTO playbacks(source, source_id, user_id, user_name, item_id, item_name, item_type, season_number, started_at, ended_at, duration_s) VALUES
                ('jellystat', 'js:1', 'u1', 'alice', 'e-gone', 'The Pond', 'Episode', 3, 100, 400, 300),
                ('jellystat', 'js:2', 'u1', 'alice', 'e-half', 'The Big Meadow', 'Episode', 3, 100000, 100300, 300),
                ('jellystat', 'js:3', 'u1', 'alice', 'e-season', 'The Orchard', 'Episode', NULL, 200000, 200300, 300);",
        )
        .unwrap();
        backfill_playbacks(&c).unwrap();
        let se = |source_id: &str| -> (Option<i64>, Option<i64>) {
            c.query_row("SELECT season_number, episode_number FROM playbacks WHERE source_id = ?1", [source_id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
        };
        assert_eq!(se("js:1"), (Some(3), None), "a title the library does not hold");
        assert_eq!(se("js:2"), (Some(3), Some(4)), "a title with an episode number and no season");
        // What the library does know is still filled in, as before.
        assert_eq!(se("js:3"), (Some(6), None));
    }

    #[test]
    fn keeps_the_billed_cast_and_directors_and_replaces_them_on_the_next_read() {
        let conn = crate::db::test_conn();
        let mut people: Vec<Value> = (0..20).map(|n| json!({ "Id": format!("a{n}"), "Name": format!("Actor {n}"), "Type": "Actor", "Role": "Extra" })).collect();
        people[0]["PrimaryImageTag"] = json!("tag");
        people.push(json!({ "Id": "d1", "Name": "Jane Doe", "Type": "Director" }));
        people.push(json!({ "Id": "w1", "Name": "A Writer", "Type": "Writer" }));
        // The same person acting in and directing a title is two credits.
        people.push(json!({ "Id": "a0", "Name": "Actor 0", "Type": "Director" }));
        store_people(&conn, &json!({ "Id": "AB-CD", "People": people })).unwrap();

        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM item_people WHERE kind = 'Actor'"), MAX_ACTORS as i64);
        assert_eq!(count("SELECT COUNT(*) FROM item_people WHERE kind = 'Director'"), 2);
        assert_eq!(count("SELECT COUNT(*) FROM item_people WHERE item_id = '1:abcd'"), MAX_ACTORS as i64 + 2);
        assert_eq!(count("SELECT has_image FROM item_people WHERE person_id = '1:a0' AND kind = 'Actor'"), 1);

        store_people(&conn, &json!({ "Id": "AB-CD", "People": [{ "Id": "d2", "Name": "John Roe", "Type": "Director" }] })).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM item_people"), 1);
    }

    #[test]
    fn losing_every_library_or_user_at_once_is_always_a_broken_read() {
        assert!(whole_set_vanished(0, 5), "five libraries down to none is a broken read");
        assert!(whole_set_vanished(0, 1), "even one set going to zero is caught");
        assert!(!whole_set_vanished(4, 5), "losing one of five is normal");
        assert!(!whole_set_vanished(0, 0), "nothing held, nothing lost");
        assert!(!whole_set_vanished(3, 3), "unchanged");
    }

    #[test]
    fn only_a_clearly_broken_read_is_refused_ordinary_shrink_is_normal() {
        // The guard is for the "Jellyfin broke my program" case (a stocked library that reads back
        // empty, or a big one gutted to almost nothing), not for ordinary churn. A real install losing
        // most of a small library (37 clips down to 3 as their files go) must NOT be mistaken for a
        // fault, or the guard turns a normal day into an outage.
        assert!(trustworthy_removal(3, 37), "a 37-item library down to 3 is ordinary churn, not a fault");
        assert!(trustworthy_removal(0, 37), "a small library reading empty is allowed, not a crash");
        assert!(trustworthy_removal(100, 1244), "8% of a mid library surviving is allowed");
        // First sync (nothing stored) and genuinely-new sets are always fine.
        assert!(trustworthy_removal(0, 0));
        assert!(trustworthy_removal(4000, 0));
        // Ordinary churn on a big library is fine.
        assert!(trustworthy_removal(4800, 5000), "4% churn is normal");
        assert!(trustworthy_removal(600, 5000), "12% surviving is allowed");
        // Clearly broken: a sizeable library read empty, or gutted to under 5% with a big loss.
        assert!(!trustworthy_removal(0, 16743), "a stocked library read empty is a broken read");
        assert!(!trustworthy_removal(0, 200), "at the empty-floor, an empty read is refused");
        assert!(!trustworthy_removal(3, 16743), "thousands down to three is a broken read");
        assert!(!trustworthy_removal(200, 4773), "under 5% of a big library surviving is refused");
        // But an empty read of a set below the floor, and a shrink that removes fewer than the wipe
        // floor however small the survivor, are treated as ordinary.
        assert!(trustworthy_removal(0, 199), "just below the empty-floor is allowed");
        assert!(trustworthy_removal(1, 900), "removing under the wipe-floor is ordinary, even to one");
    }
}
