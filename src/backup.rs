//! FinStats' own backups: everything that cannot be had again from Jellyfin, in one file.
//!
//! The format is gzip-compressed JSON Lines (`finstats-backup-YYYYMMDD-HHMMSS.jsonl.gz`). The first
//! line describes the backup; every other line is one row, `{"t": "<table>", "r": {column: value}}`.
//! A row is written and read back *by column name*, so a backup from an older FinStats restores into
//! a newer one (missing columns take their defaults) and the other way round (unknown columns are
//! dropped). It streams both ways: size is bounded by disk, not memory.
//!
//! What is in it: plays and their timelines, manual seen-marks, permissions, home addresses, the
//! server log, known devices, security alerts, FinStats' own audit log, watchlists, titles located by hand, dismissed
//! findings, each person's look and the settings ([`TABLES`]). What is not, on purpose: the Jellyfin address and API
//! key, sign-in sessions, API keys, and the library itself (items, people, played flags), which the next sync
//! reads from Jellyfin again. A backup is still a complete viewing history with IP addresses in it:
//! treat the file accordingly.
//!
//! Restoring *merges*. A play that is already there (same import id, or same user, item and start)
//! is skipped, so restoring twice, or into an instance that has been running for a while, is safe.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::db::rusqlite::types::ValueRef;
use crate::db::rusqlite::{Connection, OptionalExtension, params_from_iter};
use crate::db::{self, Db, SqlValue};
use crate::state::{Settings, Tasks};

/// What a backup's first line says it is. 2 since 2.5.0: its ids carry their server (`ids.rs`). A file of format 1 names
/// everybody and every title as the one server there was did, and gets that server as it is read (`each_line`); an older
/// FinStats refuses a file of format 2, which it would otherwise restore beside the history it has, every play twice.
pub const FORMAT: i64 = 2;
/// The last format whose ids carry no server.
const BEFORE_SERVERS: i64 = 1;
const PREFIX: &str = "finstats-backup-";
const SUFFIX: &str = ".jsonl.gz";

/// In the order they are written, which is also the order they must be read in: a timeline row
/// needs its play to exist.
pub(crate) const TABLES: [&str; 15] = ["playbacks", "playback_events", "manual_seen", "user_permissions", "home_addresses", "server_events", "devices", "security_alerts", "audit", "watchlist", "located", "health_dismissed", "appearance", "welcomed", "key_templates"];

/// The servers a backup's ids are counted from, for its first line.
fn servers(conn: &Connection) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare("SELECT id, COALESCE(NULLIF(TRIM(custom_name), ''), name), jellyfin_id FROM servers ORDER BY id")?;
    let rows = stmt.query_map([], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "jellyfin_id": r.get::<_, Option<String>>(2)? })))?;
    Ok(rows.collect::<db::rusqlite::Result<_>>()?)
}

pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("backups")
}

/// The moment in UTC: in local time, the hour the clocks go back named two backups the same.
pub fn new_name() -> String {
    format!("{PREFIX}{}{SUFFIX}", jiff::Timestamp::now().strftime("%Y%m%d-%H%M%S"))
}

/// A `.part` nobody has written to for this long is a backup that was killed; one written to since may be another
/// process's backup on its way (`finstats backup` beside the server), and is left to finish.
const STALE_PART: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// Give a finished `.part` its name, never over a file that has it already. The part is gone either way.
fn put_in_place(part: &Path, path: &Path) -> std::io::Result<()> {
    let placed = std::fs::hard_link(part, path);
    let _ = std::fs::remove_file(part);
    placed
}

fn with_owned_part<T>(part: &Path, action: impl FnOnce(&mut bool) -> Result<T>) -> Result<T> {
    let mut owned = true;
    let result = action(&mut owned);
    if owned && result.is_err() { let _ = std::fs::remove_file(part); }
    result
}

/// Only names FinStats itself would give a backup. This is what stands between a download or
/// delete request and the rest of the disk.
pub fn valid_name(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .and_then(|rest| rest.strip_suffix(SUFFIX))
        .is_some_and(|stamp| stamp.len() == 15 && stamp.bytes().enumerate().all(|(i, b)| if i == 8 { b == b'-' } else { b.is_ascii_digit() }))
}

#[derive(Serialize, Default, Debug)]
pub struct ExportResult {
    pub name: String,
    pub size_bytes: u64,
    pub plays: i64,
    pub rows: i64,
}

#[derive(Serialize, Default, Debug)]
pub struct RestoreResult {
    pub plays_imported: i64,
    pub plays_skipped: i64,
    pub events: i64,
    pub other_rows: i64,
    pub settings_restored: bool,
    pub from_version: Option<String>,
}

fn raw_row(row: &crate::db::rusqlite::Row) -> Map<String, Value> {
    let stmt = row.as_ref();
    let mut m = Map::new();
    for i in 0..stmt.column_count() {
        let v = match row.get_ref(i) {
            Ok(ValueRef::Integer(n)) => json!(n),
            Ok(ValueRef::Real(f)) => json!(f),
            Ok(ValueRef::Text(t)) => json!(String::from_utf8_lossy(t)),
            _ => Value::Null,
        };
        m.insert(stmt.column_name(i).unwrap_or_default().to_string(), v);
    }
    m
}

fn occupied(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn reserve_backup(dir: &Path, name: &str, mut occupied: impl FnMut(&Path) -> std::io::Result<bool>) -> Result<(String, PathBuf, PathBuf, File)> {
    // Reserve a part exclusively before entering the cleanup scope. A failed open owns nothing.
    let stamp = jiff::civil::DateTime::strptime("%Y%m%d-%H%M%S", &name[PREFIX.len()..name.len() - SUFFIX.len()])?;
    let mut reserved = None;
    for offset in 0..1024 {
        let Ok(at) = stamp.checked_sub(jiff::Span::new().seconds(offset)) else { break };
        let name = format!("{PREFIX}{}{SUFFIX}", at.strftime("%Y%m%d-%H%M%S"));
        let (part, path) = (dir.join(format!("{name}.part")), dir.join(&name));
        if occupied(&path)? { continue; }
        match db::private_new_file().open(&part) {
            Ok(file) => {
                // A completed file may have appeared while the part was being reserved.
                match occupied(&path) {
                    Ok(false) => { reserved = Some((name, part, path, file)); break; }
                    other => {
                        drop(file);
                        let _ = std::fs::remove_file(&part);
                        other?;
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    reserved.context("no free backup name in 1024 UTC seconds")
}

/// Write a backup into `dir`. The file only gets its real name once it is complete.
pub fn export(db: &Db, dir: &Path, tasks: Option<(&Tasks, &'static str)>) -> Result<ExportResult> {
    export_named(db, dir, tasks, new_name())
}

fn export_named(db: &Db, dir: &Path, tasks: Option<(&Tasks, &'static str)>, name: String) -> Result<ExportResult> {
    db::private_dir(dir).context("creating the backups folder")?;
    // A partial file nobody has written to for a while was a backup that was killed. Only files with a backup's own name
    // are touched, and none that may still be on its way.
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let file = e.file_name();
            let idle = e.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().unwrap_or_default() >= STALE_PART);
            if idle && file.to_str().and_then(|n| n.strip_suffix(".part")).is_some_and(valid_name) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let report = |msg: String, p: f64| {
        if let Some((t, id)) = tasks {
            t.update(id, msg, Some(p));
        }
    };

    let mut conn = db.conn()?;
    // One read transaction: the file is a snapshot of a single moment even while plays keep arriving. Deferred by name,
    // because a pooled connection's transactions take the write lock by default and this one must never hold it.
    let tx = conn.transaction_with_behavior(crate::db::rusqlite::TransactionBehavior::Deferred)?;
    let count = |table: &str| -> Result<i64> { Ok(tx.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?) };
    let mut counts = Map::new();
    for t in TABLES {
        counts.insert(t.to_string(), json!(count(t)?));
    }
    let total: i64 = counts.values().filter_map(Value::as_i64).sum::<i64>().max(1);

    let (name, part, path, file) = reserve_backup(dir, &name, occupied)?;
    with_owned_part(&part, |owned| {
        let mut out = GzEncoder::new(BufWriter::with_capacity(1 << 20, file), Compression::new(6));
        let header = json!({
            "finstats_backup": FORMAT, "app_version": env!("CARGO_PKG_VERSION"), "created_at": db::now(),
            "server_name": crate::servers::named(&tx, crate::ids::FIRST)?.map(|(name, _)| name), "counts": counts.clone(),
            // Which server each number in front of an id is, by what Jellyfin calls it and the id it gives itself: never
            // its address or its key.
            "servers": servers(&tx)?,
        });
        writeln!(out, "{header}")?;
        if let Some(raw) = db::get_setting(&tx, "settings")? {
            writeln!(out, "{}", json!({ "t": "settings", "r": { "key": "settings", "value": raw } }))?;
        }
        let mut written = 0i64;
        for table in TABLES {
            // Most of these tables are WITHOUT ROWID and come out in primary-key order by themselves.
            let order = if matches!(table, "playbacks" | "playback_events" | "server_events" | "audit") { " ORDER BY id" } else { "" };
            let mut stmt = tx.prepare(&format!("SELECT * FROM {table}{order}"))?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                serde_json::to_writer(&mut out, &json!({ "t": table, "r": raw_row(row) }))?;
                out.write_all(b"\n")?;
                written += 1;
                if written % 5000 == 0 {
                    report(crate::i18n::t("server.backup.writing", &[("table", table.into()), ("done", written.into()), ("total", total.into())]), written as f64 / total as f64);
                }
            }
        }
        out.finish()?.into_inner().map_err(|e| anyhow::anyhow!("{e}"))?.sync_all()?;
        *owned = false; // Placement consumes the part, including on failure.
        put_in_place(&part, &path).with_context(|| format!("naming {}", path.display()))?;
        Ok(ExportResult { name: name.clone(), size_bytes: std::fs::metadata(&path)?.len(), plays: counts["playbacks"].as_i64().unwrap_or(0), rows: written })
    })
}

/// The backups on disk, newest first.
pub fn list(dir: &Path) -> Vec<Value> {
    let mut out: Vec<(i64, Value)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if !valid_name(&name) {
                return None;
            }
            let meta = e.metadata().ok()?;
            let at = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
            Some((at, json!({ "name": name, "size_bytes": meta.len(), "created_at": at })))
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1["name"].as_str().cmp(&a.1["name"].as_str())));
    out.into_iter().map(|(_, v)| v).collect()
}

pub fn newest_at(dir: &Path) -> Option<i64> {
    list(dir).first().and_then(|b| b["created_at"].as_i64())
}

/// Keep the newest `keep` backups, counting those a manager asked for by hand (`requested`) apart from the rest: each
/// kind keeps its own newest `keep`. Returns how many were removed.
///
/// A hard delete, and on purpose not the trash: the owner chose how many backups to keep, and every copy pruned going
/// to the trash for a month would double the disk the backups take. Only a person's delete is undoable ([`move_to_trash`]),
/// and the trash is out of what is counted here. A manager is not an administrator: counted together, a few runs by hand
/// pushed every backup the schedule and the administrator had made out, for good.
pub fn prune(dir: &Path, keep: usize, requested: &HashSet<String>) -> usize {
    let mut removed = 0;
    let (mut asked, mut other) = (0usize, 0usize);
    for b in list(dir) {
        let Some(name) = b["name"].as_str() else { continue };
        let seen = if requested.contains(name) { &mut asked } else { &mut other };
        *seen += 1;
        if *seen > keep.max(1) && std::fs::remove_file(dir.join(name)).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Settings key: the backups a manager wrote by hand, which [`prune`] counts apart. Not in a backup: only the settings
/// blob travels.
pub const REQUESTED_KEY: &str = "backups_requested";

// ---------------------------------------------------------------- the trash

/// Where a deleted backup waits: `<backups>/deleted/<name>.<unix deleted_at>`. The moment it was deleted is in the
/// name, so the disk alone says when it goes, and a rename keeps the file's own time, so it is still dated as made.
pub fn trash_dir(dir: &Path) -> PathBuf {
    dir.join("deleted")
}

/// A name in the trash, read back: the backup it was, and when it was deleted. Only names the trash itself writes.
fn in_trash(file: &str) -> Option<(&str, i64)> {
    let (name, at) = file.rsplit_once('.')?;
    if !valid_name(name) || at.is_empty() || !at.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((name, at.parse().ok()?))
}

#[derive(Debug)]
pub enum TrashError {
    /// Not one of FinStats' own backup names: nothing outside them is ever moved.
    NotABackup,
    NotFound,
    /// Coming back, a file of that name is there already.
    Taken,
    Io(std::io::Error),
}

/// Move a backup into the trash. When it was deleted.
pub fn move_to_trash(dir: &Path, name: &str, now: i64) -> Result<i64, TrashError> {
    if !valid_name(name) {
        return Err(TrashError::NotABackup);
    }
    let from = dir.join(name);
    if !from.is_file() {
        return Err(TrashError::NotFound);
    }
    std::fs::create_dir_all(trash_dir(dir)).map_err(TrashError::Io)?;
    std::fs::rename(&from, trash_dir(dir).join(format!("{name}.{now}"))).map_err(TrashError::Io)?;
    Ok(now)
}

/// Take a backup out of the trash, back under its own name, unless a file has taken that name since. When it had been
/// deleted. With the same backup in the trash more than once, the latest deletion comes back.
pub fn take_out_of_trash(dir: &Path, name: &str) -> Result<i64, TrashError> {
    if !valid_name(name) {
        return Err(TrashError::NotABackup);
    }
    let latest = trashed(dir).into_iter().find(|t| t["name"].as_str() == Some(name)).and_then(|t| t["deleted_at"].as_i64());
    let Some(at) = latest else { return Err(TrashError::NotFound) };
    let to = dir.join(name);
    let from = trash_dir(dir).join(format!("{name}.{at}"));
    match std::fs::hard_link(&from, &to) {
        Ok(()) => std::fs::remove_file(&from).map_err(TrashError::Io)?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(TrashError::Taken),
        Err(e) => return Err(TrashError::Io(e)),
    }
    Ok(at)
}

/// The backups in the trash, the latest deleted first, each with when it was made, deleted and goes for good.
pub fn trashed(dir: &Path) -> Vec<Value> {
    let mut out: Vec<(i64, Value)> = std::fs::read_dir(trash_dir(dir))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().to_string();
            let (name, deleted_at) = in_trash(&file)?;
            let meta = e.metadata().ok()?;
            let made = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
            Some((deleted_at, json!({ "name": name, "size_bytes": meta.len(), "created_at": made, "deleted_at": deleted_at, "purge_at": deleted_at.saturating_add(crate::trash::KEEP_S) })))
        })
        .collect();
    out.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    out.into_iter().map(|(_, v)| v).collect()
}

/// Remove for good the backups that have been in the trash for [`crate::trash::KEEP_S`]. Only names the trash wrote
/// are ever touched. How many went.
pub fn purge_trashed(dir: &Path, now: i64) -> usize {
    let mut removed = 0;
    for e in std::fs::read_dir(trash_dir(dir)).into_iter().flatten().flatten() {
        let file = e.file_name().to_string_lossy().to_string();
        if in_trash(&file).is_some_and(|(_, at)| at <= now - crate::trash::KEEP_S) && std::fs::remove_file(e.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn table_columns(conn: &Connection, table: &str) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))?;
    let cols = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<HashSet<_>, _>>()?;
    Ok(cols)
}

fn sql_value(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => (*b as i64).into(),
        Value::Number(n) => n.as_i64().map(SqlValue::from).or_else(|| n.as_f64().map(SqlValue::from)).unwrap_or(SqlValue::Null),
        Value::String(s) => s.clone().into(),
        other => other.to_string().into(),
    }
}

/// A restored person's grants, never more than they have: with grants here, those that both here and the backup hold;
/// without, those of the backup's that everyone is given anyway (`defaults`, as they stand once the settings are
/// restored), so the row changes nothing they may do. Only names FinStats grants.
fn narrow_grants(conn: &Connection, row: &Map<String, Value>, defaults: &[String]) -> Result<bool> {
    let Some(user) = row.get("user_id").and_then(Value::as_str) else { return Ok(false) };
    let list = |s: &str| serde_json::from_str::<Vec<String>>(s).unwrap_or_default();
    let theirs: Vec<String> = list(row.get("permissions").and_then(Value::as_str).unwrap_or("[]")).into_iter().filter(|p| crate::auth::GRANTABLE.contains(&p.as_str())).collect();
    let here: Option<String> = conn.query_row("SELECT permissions FROM user_permissions WHERE user_id = ?1", [user], |r| r.get(0)).optional()?;
    let Some(here) = here else {
        let given: Vec<&String> = theirs.iter().filter(|p| defaults.contains(p)).collect();
        if given.is_empty() {
            return Ok(false);
        }
        let at = row.get("updated_at").and_then(Value::as_i64).unwrap_or_else(db::now);
        conn.execute("INSERT INTO user_permissions(user_id, permissions, updated_at) VALUES (?1, ?2, ?3)", crate::db::rusqlite::params![user, serde_json::to_string(&given)?, at])?;
        return Ok(true);
    };
    let mine = list(&here);
    let both: Vec<&String> = mine.iter().filter(|p| theirs.contains(p)).collect();
    if both.len() == mine.len() {
        return Ok(false);
    }
    conn.execute("UPDATE user_permissions SET permissions = ?2 WHERE user_id = ?1", crate::db::rusqlite::params![user, serde_json::to_string(&both)?])?;
    Ok(true)
}

/// Jobs whose triggers a restore never takes from the file: the backups and the location download (a schedule of their
/// own outranks the switches `narrow_settings` narrows), and the users read and the activity log, which are how a
/// disable in Jellyfin and a stranger's sign-in reach FinStats. Only an administrator schedules them.
const KEPT_SCHEDULES: [&str; 4] = ["backup", "geoip", "sync_users", "sync_events"];

/// The settings a restore brings back, never opening FinStats wider than `here` has it: who may sign in, what everyone
/// is given and whether anything may be read without an account are what both say; the addresses FinStats sends people
/// to (and puts in "Open in Jellyfin") stay this install's, and are the backup's only where this install has none.
/// A connection to the outside (the public-address lookup, the location database) is on only where both have it on,
/// and backups are kept no fewer and written no less often than here: `backup_keep: 1` in a file pruned every other
/// backup at the next run. The jobs in [`KEPT_SCHEDULES`] keep this install's triggers, or its defaults where it has
/// none, so the file's own schedules can neither stop them nor start the download. Everything else is the backup's.
fn narrow_settings(here: &Settings, mut theirs: Settings) -> Settings {
    for job in KEPT_SCHEDULES {
        match here.schedules.get(job) {
            Some(mine) => theirs.schedules.insert(job.to_string(), mine.clone()),
            None => theirs.schedules.remove(job),
        };
    }
    theirs.public_ip_lookup &= here.public_ip_lookup;
    theirs.geoip_download &= here.geoip_download;
    theirs.backup_keep = theirs.backup_keep.max(here.backup_keep);
    // 0 is off, which is the least often of all.
    theirs.backup_every_d = match (here.backup_every_d, theirs.backup_every_d) {
        (0, t) => t,
        (h, 0) => h,
        (h, t) => h.min(t),
    };
    theirs.allow_user_login &= here.allow_user_login;
    theirs.public_profiles &= here.public_profiles;
    theirs.default_permissions.retain(|p| here.default_permissions.contains(p));
    if !here.public_url.is_empty() {
        theirs.public_url = here.public_url.clone();
    }
    if !here.jellyfin_public_url.is_empty() {
        theirs.jellyfin_public_url = here.jellyfin_public_url.clone();
    }
    theirs
}

/// Insert one row by column name. Columns this database does not have are dropped; returns whether a row went in.
fn insert_row(conn: &Connection, table: &str, known: &HashSet<String>, row: &Map<String, Value>, skip: &[&str], verb: &str) -> Result<bool> {
    let cols: Vec<&String> = row.keys().filter(|k| known.contains(*k) && !skip.contains(&k.as_str())).collect();
    if cols.is_empty() {
        return Ok(false);
    }
    let sql = format!(
        "{verb} INTO {table}({}) VALUES ({})",
        cols.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", "),
        vec!["?"; cols.len()].join(", ")
    );
    let args: Vec<SqlValue> = cols.iter().map(|c| sql_value(&row[*c])).collect();
    Ok(conn.prepare_cached(&sql)?.execute(params_from_iter(args.iter()))? > 0)
}

/// Whether each of these columns of a restored row is a moment some server could have run at: from 1990, the bound an
/// import keeps, to tomorrow.
fn at_a_real_time(row: &Map<String, Value>, columns: &[&str]) -> bool {
    let until = db::now() + 86_400;
    columns.iter().all(|c| row.get(*c).and_then(Value::as_i64).is_some_and(|at| (crate::playback::IMPORTED_SINCE..=until).contains(&at)))
}

/// The furthest into a title a restored play's place (position, runtime, where it began) may be: a week.
const PLACE_MAX_S: i64 = 7 * 86_400;
/// The most pauses or seeks a restored play may count.
const COUNT_MAX: i64 = 1_000_000;

/// Keep a restored play's numbers to what a play can hold, its two ends already checked: no more time watched or
/// paused than it lasted, no place in it past [`PLACE_MAX_S`], no count past [`COUNT_MAX`] or below nothing, no
/// deletion after `now` (one in years to come is never purged), and no season or episode number a show cannot have
/// (`playback::bounded_index`). Every chart sums them, and one huge number overflowed; the pages that count from one
/// episode to the next take those numbers as they are stored.
fn bound_play(row: &mut Map<String, Value>, now: i64) {
    let span = match (row.get("started_at").and_then(Value::as_i64), row.get("ended_at").and_then(Value::as_i64)) {
        (Some(s), Some(e)) => e.saturating_sub(s).max(0),
        _ => 0,
    };
    // A number that is not a whole one (or not a number) is read as nothing: 0, or for a deletion, none.
    let mut clamp = |col: &str, max: i64| match row.get(col) {
        None | Some(Value::Null) => {}
        Some(v) => {
            let n = v.as_i64().or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f as i64));
            let fixed = match n {
                Some(n) => json!(n.clamp(0, max)),
                None if col == "deleted_at" => Value::Null,
                None => json!(0),
            };
            row.insert(col.into(), fixed);
        }
    };
    for col in ["duration_s", "paused_s"] {
        clamp(col, span);
    }
    for col in ["position_s", "runtime_s", "start_position_s"] {
        clamp(col, PLACE_MAX_S);
    }
    for col in ["pause_count", "seek_count"] {
        clamp(col, COUNT_MAX);
    }
    clamp("deleted_at", now);
    // A season or episode number no show has (or one that is no whole number) is none, as from Jellyfin or an import.
    for col in ["season_number", "episode_number"] {
        if let Some(v) = row.get(col).filter(|v| !v.is_null()) {
            let n = crate::playback::bounded_index(v.as_i64());
            row.insert(col.into(), json!(n));
        }
    }
}

/// Whether the library has this title.
fn in_library(conn: &Connection, id: Option<&str>) -> Result<bool> {
    Ok(conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM items WHERE id = ?1)")?.query_row([id], |r| r.get(0))?)
}

/// A restored audit entry's detail, saying it was restored and from which version's backup.
fn restored_detail(detail: &str, from: &str) -> String {
    let mut d = match serde_json::from_str::<Value>(detail) {
        Ok(Value::Object(m)) => m,
        Ok(other) => Map::from_iter([("detail".to_string(), other)]),
        Err(_) => Map::from_iter([("detail".to_string(), json!(detail))]),
    };
    d.insert("restored_from".into(), json!(from));
    Value::Object(d).to_string()
}

/// Merge a backup into this database. `with_settings` also brings back the settings and permissions.
///
/// The whole file is parsed once before anything is written ([`each_line`]), without a lock: invalid JSON, an unsupported
/// header or an unpacked size past the limit is refused before writing. Row shapes and SQL constraints are checked only
/// while writing, a batch at a time, each its own transaction. A failed batch rolls back, but earlier batches remain.
/// This lets the collector and everybody else write between batches: in one transaction a large or crafted file held
/// the write lock for as long as it took to read, minutes or a day. Restoring is a merge that recognises what is already
/// there, so an interrupted valid backup is finished by restoring again, the timelines of the plays it had written
/// included ([`Placed`]). Invalid rows must be corrected before retrying.
pub fn restore(db: &Db, path: &Path, with_settings: bool, tasks: Option<(&Tasks, &'static str)>) -> Result<RestoreResult> {
    restore_within(db, path, with_settings, tasks, LIMITS)
}

/// How far a file may unpack: `ratio` times its own size, but always to `floor`, and never past `cap`.
#[derive(Clone, Copy)]
struct Limits {
    ratio: u64,
    floor: u64,
    cap: u64,
}

/// A real backup gzips about ten to one; a hundred to one is no backup. A small file may still unpack to 64 MB, and
/// nothing past 64 GB is read whatever it is.
const LIMITS: Limits = Limits { ratio: 100, floor: 64 << 20, cap: 64 << 30 };

/// The most a batch holds before it is written: rows, and bytes of their lines.
const BATCH_ROWS: usize = 2_000;
const BATCH_BYTES: usize = 16 << 20;

/// The file, unpacked if it is gzipped, with how much of it has been read (for progress) and its size.
fn open_backup(path: &Path) -> Result<(Box<dyn BufRead>, std::sync::Arc<std::sync::atomic::AtomicU64>, u64)> {
    let mut file = File::open(path).context("opening the backup")?;
    let total_bytes = file.metadata()?.len().max(1);
    let mut magic = [0u8; 2];
    let gz = file.read(&mut magic)? == 2 && magic == [0x1f, 0x8b];
    file.seek(SeekFrom::Start(0))?;
    // Progress follows the compressed bytes consumed, which is the only total known up front.
    let counter = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let counted = Counted { inner: file, read: counter.clone() };
    let reader: Box<dyn BufRead> =
        if gz { Box::new(BufReader::with_capacity(1 << 20, GzDecoder::new(counted))) } else { Box::new(BufReader::with_capacity(1 << 20, counted)) };
    Ok((reader, counter, total_bytes))
}

/// Every line of the file, blank ones skipped, each with its number, parsed; the first must be a FinStats backup's
/// header. Reading stops with an error once the file has unpacked past `limits` of its own size, blank lines counted.
fn each_line(path: &Path, limits: Limits, mut f: impl FnMut(u64, Value, usize, f64) -> Result<()>) -> Result<Option<String>> {
    let (mut reader, counter, total_bytes) = open_backup(path)?;
    let most = total_bytes.saturating_mul(limits.ratio).max(limits.floor).min(limits.cap);
    let (mut line, mut unpacked, mut from_version, mut saw_header, mut format) = (String::new(), 0u64, None, false, FORMAT);
    for n in 0u64.. {
        line.clear();
        let got = crate::import::read_line_at_most(&mut reader, &mut line, crate::import::LINE_MAX).with_context(|| crate::i18n::t("server.backup.unreadable", &[]))?;
        if got == 0 {
            break;
        }
        unpacked = unpacked.saturating_add(got as u64);
        if unpacked > most {
            bail!(crate::i18n::t("server.backup.too_large", &[]));
        }
        if line.trim().is_empty() {
            continue;
        }
        let mut v: Value = serde_json::from_str(&line).with_context(|| crate::i18n::t("server.backup.not_json", &[("line", (n + 1).to_string().into())]))?;
        if !saw_header {
            let Some(said) = v["finstats_backup"].as_i64() else {
                bail!(crate::i18n::t("server.backup.not_finstats", &[]));
            };
            if said > FORMAT {
                bail!(crate::i18n::t("server.backup.newer_format", &[("format", said.to_string().into())]));
            }
            format = said;
            from_version = Some(v["app_version"].as_str().map(str::to_string));
            saw_header = true;
            continue;
        }
        // A file from before ids carried their server is the first server's: until a second can be added, there is no
        // other it could be from.
        if format <= BEFORE_SERVERS {
            crate::servers::file_row(crate::ids::FIRST, &mut v);
        } else if crate::servers::not_of(crate::ids::FIRST, &v).is_some() {
            // A file that says its ids carry their server, with one that does not or that names a server FinStats does
            // not follow: FinStats did not write that, and kept as written it would be history that is nobody's.
            bail!(crate::i18n::t("server.backup.not_finstats", &[]));
        }
        let done = counter.load(std::sync::atomic::Ordering::Relaxed) as f64 / total_bytes as f64;
        f(n, v, line.len(), done)?;
    }
    from_version.ok_or_else(|| anyhow::anyhow!(crate::i18n::t("server.import.empty_file", &[])))
}

/// What a restore carries from one batch to the next.
struct Restoring {
    with_settings: bool,
    merge_window_s: i64,
    res: RestoreResult,
    known: HashMap<&'static str, HashSet<String>>,
    // Old play id: where that play is here. A play this install had some other way is absent: its timeline is its own.
    play_ids: HashMap<i64, Placed>,
    settings_raw: Option<String>,
    /// One grant row per person, the narrowest the file gives them ([`hold_grant`]).
    grants: HashMap<String, Map<String, Value>>,
    /// Audit rows at or past this id are the restore's own; a double is looked for below it, and among those by hash.
    audit_from: i64,
    audit_written: HashSet<u64>,
    // The play whose timeline is being written (its id here) and how much of it is here, never past what the collector
    // keeps of one. A file tells one play's timeline after another's, so this is read when the rows turn to another
    // play and not kept for each: kept for every play with a timeline, it grew with the history.
    timeline: Option<(i64, usize)>,
}

/// Where a play of the file is here: written by this run, or by an earlier run of a restore that was cut short, which
/// left the play and had not come to its timeline (every play is written before any timeline row).
#[derive(Clone, Copy)]
struct Placed {
    id: i64,
    was_here: bool,
}

/// A restored play that is here already, by the id it was given when it was restored.
const PLAY_HERE: &str = "SELECT id FROM playbacks WHERE source_id = ?1";
/// Marks a restored play as a theme song when it is one by the rule for plays from before the mark ("Backups").
const MARK_THEME_SONG: &str = concat!("UPDATE playbacks SET extra_type = 'ThemeSong' WHERE id = ?1 AND ", crate::unmarked_theme_song_sql!());
/// How much of its timeline a play has, counted in `idx_pbe_playback` alone.
const EVENTS_HERE: &str = "SELECT COUNT(*) FROM playback_events WHERE playback_id = ?1";
/// Whether a play has this timeline row already: the same moment, kind and place.
const EVENT_HERE: &str = "SELECT 1 FROM playback_events WHERE playback_id = ?1 AND at IS ?2 AND kind IS ?3 AND position_s IS ?4";

fn restore_within(db: &Db, path: &Path, with_settings: bool, tasks: Option<(&Tasks, &'static str)>, limits: Limits) -> Result<RestoreResult> {
    // The whole file, read and parsed before anything is written, and without a lock.
    let from_version = each_line(path, limits, |_, _, _, _| Ok(()))?;

    let mut conn = db.conn()?;
    let mut known: HashMap<&'static str, HashSet<String>> = HashMap::new();
    for t in TABLES {
        known.insert(t, table_columns(&conn, t)?);
    }
    let mut st = Restoring {
        with_settings,
        // This install's own idea of how far apart two sightings can be and still be one viewing.
        merge_window_s: Settings::load(&conn)?.merge_window_s,
        res: RestoreResult { from_version, ..Default::default() },
        known,
        play_ids: HashMap::new(),
        settings_raw: None,
        grants: HashMap::new(),
        audit_from: conn.query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM audit", [], |r| r.get(0))?,
        audit_written: HashSet::new(),
        timeline: None,
    };
    let (mut batch, mut bytes): (Vec<Value>, usize) = (vec![], 0);
    let write = |conn: &mut Connection, batch: &mut Vec<Value>, st: &mut Restoring| -> Result<()> {
        let tx = conn.transaction()?;
        for v in batch.drain(..) {
            apply(&tx, &v, st)?;
        }
        tx.commit()?;
        Ok(())
    };
    each_line(path, limits, |_, v, len, done| {
        batch.push(v);
        bytes += len;
        if batch.len() >= BATCH_ROWS || bytes >= BATCH_BYTES {
            write(&mut conn, &mut batch, &mut st)?;
            bytes = 0;
            if let Some((t, id)) = tasks {
                t.update(id, crate::i18n::t("server.backup.restoring", &[("count", st.res.plays_imported.into())]), Some(done.min(0.97)));
            }
        }
        Ok(())
    })?;
    write(&mut conn, &mut batch, &mut st)?;

    let tx = conn.transaction()?;
    let mut res = std::mem::take(&mut st.res);
    if with_settings {
        if let Some(raw) = st.settings_raw.take() {
            // Through the type, so a backup cannot plant values this version would refuse. What cannot be
            // read at all is left out, never read as the defaults: that would reset every setting there is.
            match serde_json::from_str::<Settings>(&raw) {
                Ok(parsed) if parsed.validate().is_ok() => {
                    db::set_setting(&tx, "settings", &serde_json::to_string(&narrow_settings(&Settings::load(&tx)?, parsed))?)?;
                    res.settings_restored = true;
                }
                Ok(_) => tracing::warn!("the backup's settings were not restored: this version refuses them"),
                Err(e) => tracing::warn!("the backup's settings were not restored: {e}"),
            }
        }
        let defaults = Settings::load(&tx)?.default_permissions;
        for row in st.grants.values() {
            if narrow_grants(&tx, row, &defaults)? {
                res.other_rows += 1;
            }
        }
    }
    if let Some((t, id)) = tasks {
        t.update(id, crate::i18n::t("server.backup.linking", &[]), Some(0.98));
    }
    let settings = Settings::load(&tx)?;
    crate::network::set_manual(&tx, &settings.home_addresses)?;
    crate::network::reclassify(&tx)?;
    crate::sync::backfill_playbacks(&tx)?;
    crate::playback::backfill_seek_origins(&tx)?;
    tx.commit()?;
    // Who watched together is derived data with a transaction of its own; the restore itself is already safe, and says so
    // whatever becomes of this.
    db::after_commit("the restore", crate::groups::detect(&mut conn, settings.group_window_s, None));
    Ok(res)
}

/// Whether an audit row is already written down, among the rows this install had before the restore (`?7` is where the
/// restore's own begin): a row with the same moment was otherwise compared with every one the restore had written, and a
/// file of rows sharing one moment made each check longer than the last. The restore's own are known by hash. It is
/// read through `idx_audit_double`, which holds every value it compares: through the moment alone, the same file restored
/// a second time read every row of that moment for each.
const AUDIT_DOUBLE: &str = "SELECT COUNT(*) FROM audit WHERE at = ?1 AND id < ?7 AND kind = ?2 AND COALESCE(user_id, '') = COALESCE(?3, '')
     AND COALESCE(target, '') = COALESCE(?4, '') AND detail IN (?5, ?6)";

/// The most people a restore holds grants for: a household many times over. Past it, a row for somebody new is left out.
const GRANTS_HELD: usize = 10_000;

/// Hold one grant row until the settings are in place: one per person, the narrowest of what the rows say for them,
/// since a restore only ever narrows ([`narrow_grants`]). Every row was held, and applied in the restore's last
/// transaction, so a file of grant rows held memory and the write lock in proportion. Only the person, their grants and
/// when are held, and of the grants only names FinStats grants, each once: a row was held whole, and a long list of one
/// name compared name by name with the next.
fn hold_grant(held: &mut HashMap<String, Map<String, Value>>, row: &Map<String, Value>) {
    let Some(user) = row.get("user_id").and_then(Value::as_str) else { return };
    // Names FinStats grants, each once, in the order the row gives them.
    let list = |r: &Map<String, Value>| {
        let mut names: Vec<&'static str> = vec![];
        for p in serde_json::from_str::<Vec<String>>(r.get("permissions").and_then(Value::as_str).unwrap_or("[]")).unwrap_or_default() {
            if let Some(known) = crate::auth::GRANTABLE.iter().find(|g| **g == p)
                && !names.contains(known)
            {
                names.push(known);
            }
        }
        names
    };
    let as_text = |names: &[&str]| json!(serde_json::to_string(names).unwrap_or_else(|_| "[]".into()));
    let room = held.len() < GRANTS_HELD;
    match held.get_mut(user) {
        Some(kept) => {
            let theirs = list(row);
            let both: Vec<&str> = list(kept).into_iter().filter(|p| theirs.contains(p)).collect();
            kept.insert("permissions".into(), as_text(&both));
        }
        None if room => {
            let mut kept = Map::new();
            kept.insert("user_id".into(), json!(user));
            kept.insert("permissions".into(), as_text(&list(row)));
            if let Some(at) = row.get("updated_at") {
                kept.insert("updated_at".into(), at.clone());
            }
            held.insert(user.to_string(), kept);
        }
        None => {}
    }
}

/// Write one row of the backup.
fn apply(tx: &Connection, v: &Value, st: &mut Restoring) -> Result<()> {
    let (Some(table), Some(row)) = (v["t"].as_str(), v["r"].as_object()) else { return Ok(()) };
    match table {
        // Only the settings themselves: a newer FinStats may keep other rows in that table, and none of them is these.
        "settings" if row.get("key").and_then(Value::as_str) == Some("settings") => st.settings_raw = row.get("value").and_then(Value::as_str).map(str::to_string),
        "settings" => {}
        // A play from no time a server ran at, or one that ends before it starts, is no play: the bound an import keeps.
        "playbacks" if !at_a_real_time(row, &["started_at", "ended_at"]) || row.get("started_at").and_then(Value::as_i64) > row.get("ended_at").and_then(Value::as_i64) => {}
        "playbacks" => {
            let mut row = row.clone();
            bound_play(&mut row, db::now());
            // A play FinStats saw itself keeps its source, and an id that says it was restored: only a play this
            // install saw opens its item's picture or stands for a duplicate (`playback::restored_id`).
            let source = row.get("source").and_then(Value::as_str).unwrap_or(crate::collector::SOURCE).to_string();
            if source == crate::collector::SOURCE {
                let restored = crate::playback::restored_id(
                    row.get("user_id").and_then(Value::as_str).unwrap_or_default(),
                    row.get("started_at").and_then(Value::as_i64).unwrap_or_default(),
                    row.get("ended_at").and_then(Value::as_i64).unwrap_or_default(),
                );
                row.insert("source".into(), json!(source));
                row.insert("source_id".into(), json!(restored));
            }
            let exists = crate::playback::already_recorded(
                tx,
                crate::playback::Play {
                    source: &source,
                    source_id: row.get("source_id").and_then(Value::as_str),
                    user_id: row.get("user_id").and_then(Value::as_str).unwrap_or_default(),
                    item_id: row.get("item_id").and_then(Value::as_str).unwrap_or_default(),
                    started_at: row.get("started_at").and_then(Value::as_i64).unwrap_or_default(),
                    ended_at: row.get("ended_at").and_then(Value::as_i64).unwrap_or_default(),
                },
                st.merge_window_s,
            )?;
            if exists {
                // One an earlier run of this restore wrote is known by the id it was given then, and its timeline may
                // still be to come: the run stopped before it, and every play was skipped here with its timeline.
                if let (Some(old), Some(id)) = (row.get("id").and_then(Value::as_i64), row.get("source_id").and_then(Value::as_str))
                    && let Some(here) = tx.prepare_cached(PLAY_HERE)?.query_row([id], |r| r.get(0)).optional()?
                {
                    st.play_ids.insert(old, Placed { id: here, was_here: true });
                }
                st.res.plays_skipped += 1;
                return Ok(());
            }
            // Nothing restored is still playing, and who watched together is worked out again afterwards.
            row.insert("active".into(), json!(0));
            if insert_row(tx, "playbacks", &st.known["playbacks"], &row, &["id", "group_id"], "INSERT")? {
                let id = tx.last_insert_rowid();
                // A backup from before theme media was marked (2.5.1) says nothing of it: its plays are judged as the
                // migration judged the ones it found. One made since says it on every play, null or not.
                if !row.contains_key("extra_type") {
                    tx.prepare_cached(MARK_THEME_SONG)?.execute([id])?;
                }
                if let Some(old) = row.get("id").and_then(Value::as_i64) {
                    st.play_ids.insert(old, Placed { id, was_here: false });
                }
                st.res.plays_imported += 1;
            }
        }
        "playback_events" => {
            let Some(&Placed { id: new_id, was_here }) = row.get("playback_id").and_then(Value::as_i64).and_then(|old| st.play_ids.get(&old)) else { return Ok(()) };
            // As many as the collector keeps of one play, and no more, what an earlier run brought counted.
            let kept = match st.timeline {
                Some((play, kept)) if play == new_id => kept,
                _ => tx.prepare_cached(EVENTS_HERE)?.query_row([new_id], |r| r.get::<_, i64>(0))?.max(0) as usize,
            };
            st.timeline = Some((new_id, kept));
            if kept >= crate::playback::EVENTS_PER_PLAY {
                return Ok(());
            }
            let mut row = row.clone();
            row.insert("playback_id".into(), json!(new_id));
            for col in ["position_s", "from_s"] {
                if let Some(n) = row.get(col).and_then(Value::as_i64) {
                    row.insert(col.into(), json!(n.clamp(0, PLACE_MAX_S)));
                }
            }
            // What an earlier run brought of it is not brought again: twice is still once.
            let part = |col: &str| row.get(col).map(sql_value).unwrap_or(SqlValue::Null);
            if was_here && tx.prepare_cached(EVENT_HERE)?.exists(params_from_iter([SqlValue::from(new_id), part("at"), part("kind"), part("position_s")].iter()))? {
                return Ok(());
            }
            if insert_row(tx, "playback_events", &st.known["playback_events"], &row, &["id"], "INSERT")? {
                st.timeline = Some((new_id, kept + 1));
                st.res.events += 1;
            }
        }
        // A restore may take a grant away and never gives one back ([`narrow_grants`]), once the settings it narrows
        // against are in place.
        "user_permissions" => {
            if st.with_settings {
                hold_grant(&mut st.grants, row);
            }
        }
        // Which addresses are home decides which plays are local and where "home" is on the map: a setting, so only with
        // the settings, and only those somebody typed in (a looked-up one is this network's, found again here).
        "home_addresses" if !st.with_settings || row.get("source").and_then(Value::as_str) != Some("manual") => {}
        // Where the owner said a title is, only where this library has that title: otherwise the file chooses which
        // title orphaned plays are attached to.
        "located" if !in_library(tx, row.get("to_id").and_then(Value::as_str))? => {}
        // A moment no server ran at: one row of the log from years to come stopped every later read of it.
        "server_events" | "devices" if !at_a_real_time(row, if table == "devices" { &["first_seen", "last_seen"] } else { &["date"] }) => {}
        // `located`: where the owner said a title is; `health_dismissed`: a finding set aside; `appearance`: how FinStats
        // looks to a person; `welcomed`: who has had the welcome. A choice this database already has for the same id,
        // finding or person stands.
        "manual_seen" | "home_addresses" | "server_events" | "devices" | "located" | "health_dismissed" | "appearance" | "welcomed" => {
            let t = TABLES.iter().find(|t| **t == table).copied().unwrap_or("devices");
            if insert_row(tx, t, &st.known[t], row, &[], "INSERT OR IGNORE")? {
                st.res.other_rows += 1;
            }
        }
        // Somebody's own templates for API keys. Its id means nothing here, and one of the same name this database has stands.
        "key_templates" => {
            if insert_row(tx, table, &st.known["key_templates"], row, &["id"], "INSERT OR IGNORE")? {
                st.res.other_rows += 1;
            }
        }
        // Somebody's list: one entry per title and person, the older date kept.
        "watchlist" if crate::watchlist::restore_row(tx, row)? => st.res.other_rows += 1,
        "watchlist" => {}
        // Its own ids mean nothing here; `dedupe` keeps an alert this database already has from doubling.
        // A pair of places set aside never alerts again, so without the settings an alert comes back as one to look at.
        "security_alerts" => {
            let mut row = row.clone();
            if !st.with_settings {
                row.insert("muted".into(), json!(0));
            }
            if insert_row(tx, table, &st.known["security_alerts"], &row, &["id"], "INSERT OR IGNORE")? {
                st.res.other_rows += 1;
            }
        }
        // Its ids mean nothing here either, and it has no natural key: a row is appended unless the
        // same thing, by the same person, at the same moment, is already written down.
        // Each says it was restored and from what, so nothing a file says reads as this install's own record.
        "audit" => {
            let get = |k: &str| row.get(k).cloned().unwrap_or(Value::Null);
            let detail = get("detail");
            let marked = restored_detail(detail.as_str().unwrap_or("{}"), st.res.from_version.as_deref().unwrap_or("unknown"));
            let key = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                for k in ["at", "kind", "user_id", "target"] {
                    get(k).to_string().hash(&mut h);
                }
                marked.hash(&mut h);
                h.finish()
            };
            if st.audit_written.contains(&key) {
                return Ok(());
            }
            let dup: i64 = tx.query_row(
                AUDIT_DOUBLE,
                params_from_iter([sql_value(&get("at")), sql_value(&get("kind")), sql_value(&get("user_id")), sql_value(&get("target")), sql_value(&detail), SqlValue::from(marked.clone()), SqlValue::from(st.audit_from)].iter()),
                |r| r.get(0),
            )?;
            let mut row = row.clone();
            row.insert("detail".into(), json!(marked));
            if dup == 0 && insert_row(tx, "audit", &st.known["audit"], &row, &["id"], "INSERT")? {
                st.audit_written.insert(key);
                st.res.other_rows += 1;
            }
        }
        _ => {} // a table from a newer FinStats
    }
    Ok(())
}

struct Counted {
    inner: File,
    read: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read.fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservation_exhaustion_preserves_all_1024_names_and_leaves_no_part() {
        let tmp = std::env::temp_dir().join(format!("finstats-exhaust-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        db::private_dir(&tmp).unwrap();
        let stamp = jiff::civil::date(2026, 10, 30).at(0, 0, 0, 0);
        for offset in 0..1024 {
            let at = stamp - jiff::Span::new().seconds(offset);
            std::fs::write(tmp.join(format!("{PREFIX}{}{SUFFIX}", at.strftime("%Y%m%d-%H%M%S"))), offset.to_string()).unwrap();
        }
        let start = std::time::Instant::now();
        assert!(reserve_backup(&tmp, "finstats-backup-20261030-000000.jsonl.gz", occupied).is_err());
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 1024);
        for offset in 0..1024 {
            let at = stamp - jiff::Span::new().seconds(offset);
            assert_eq!(std::fs::read(tmp.join(format!("{PREFIX}{}{SUFFIX}", at.strftime("%Y%m%d-%H%M%S")))).unwrap(), offset.to_string().as_bytes());
        }
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn completed_file_appearing_after_reservation_releases_only_owned_part() {
        let tmp = std::env::temp_dir().join(format!("finstats-reserve-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        db::private_dir(&tmp).unwrap();
        let name = "finstats-backup-20261030-000000.jsonl.gz";
        let mut checks = 0;
        let (made, part, _, file) = reserve_backup(&tmp, name, |path| {
            checks += 1;
            if checks == 2 {
                assert!(tmp.join(format!("{name}.part")).exists());
                std::fs::write(path, b"another export")?;
            }
            occupied(path)
        }).unwrap();
        assert_eq!(made, "finstats-backup-20261029-235959.jsonl.gz");
        assert!(!tmp.join(format!("{name}.part")).exists());
        assert_eq!(std::fs::read(tmp.join(name)).unwrap(), b"another export");
        drop(file);
        std::fs::remove_file(part).unwrap();
        std::fs::write(tmp.join(&made), b"second occupied").unwrap();
        let (made, part, _, file) = reserve_backup(&tmp, name, occupied).unwrap();
        assert_eq!(made, "finstats-backup-20261029-235958.jsonl.gz");
        assert_eq!(std::fs::read(tmp.join("finstats-backup-20261029-235959.jsonl.gz")).unwrap(), b"second occupied");
        drop(file);
        std::fs::remove_file(part).unwrap();
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn export_skips_dangling_completed_and_part_symlinks() {
        let tmp = std::env::temp_dir().join(format!("finstats-export-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        db::private_dir(&tmp).unwrap();
        let db = Db::open(&tmp.join("test.db")).unwrap();
        let folder = dir(&tmp);
        db::private_dir(&folder).unwrap();
        let name = "finstats-backup-20261030-000000.jsonl.gz";
        let completed = folder.join(name);
        let part = folder.join("finstats-backup-20261029-235959.jsonl.gz.part");
        std::os::unix::fs::symlink("missing", &completed).unwrap();
        std::os::unix::fs::symlink("missing-part", &part).unwrap();
        let made = export_named(&db, &folder, None, name.into()).unwrap();
        assert_eq!(made.name, "finstats-backup-20261029-235958.jsonl.gz");
        assert_eq!(std::fs::read_link(completed).unwrap(), PathBuf::from("missing"));
        assert_eq!(std::fs::read_link(part).unwrap(), PathBuf::from("missing-part"));
        assert!(!folder.join("missing-part").exists());
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn trash_restore_preserves_a_dangling_destination_and_its_source() {
        let tmp = std::env::temp_dir().join(format!("finstats-trash-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(trash_dir(&tmp)).unwrap();
        let name = "finstats-backup-20261030-000000.jsonl.gz";
        let source = trash_dir(&tmp).join(format!("{name}.2000000000"));
        std::fs::write(&source, b"trashed").unwrap();
        std::os::unix::fs::symlink("missing", tmp.join(name)).unwrap();
        assert!(matches!(take_out_of_trash(&tmp, name), Err(TrashError::Taken)));
        assert_eq!(std::fs::read(&source).unwrap(), b"trashed");
        assert_eq!(std::fs::read_link(tmp.join(name)).unwrap(), PathBuf::from("missing"));
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn failed_placement_does_not_clean_another_writers_part() {
        let tmp = std::env::temp_dir().join(format!("finstats-handoff-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let part = tmp.join("x.part");
        std::fs::write(&part, b"ours").unwrap();
        let result: Result<()> = with_owned_part(&part, |owned| {
            *owned = false;
            let failed = put_in_place(&part, &tmp.join("missing/x"));
            assert!(failed.is_err());
            std::fs::write(&part, b"another writer").unwrap();
            failed?;
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&part).unwrap(), b"another writer");
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn export_preserves_a_fresh_occupied_part_and_uses_another_name() {
        collision_export(true);
    }

    #[test]
    fn export_preserves_an_occupied_completed_backup_and_uses_another_name() {
        collision_export(false);
    }

    fn collision_export(part: bool) {
        let tmp = std::env::temp_dir().join(format!("finstats-collision-{part}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        db::private_dir(&tmp).unwrap();
        let db = Db::open(&tmp.join("test.db")).unwrap();
        let folder = dir(&tmp);
        db::private_dir(&folder).unwrap();
        let name = "finstats-backup-20261030-000000.jsonl.gz";
        let occupied = folder.join(format!("{name}{}", if part { ".part" } else { "" }));
        std::fs::write(&occupied, b"keep these bytes").unwrap();
        let made = export_named(&db, &folder, None, name.into());
        assert_eq!(std::fs::read(&occupied).unwrap(), b"keep these bytes");
        let made = made.unwrap();
        assert_eq!(made.name, "finstats-backup-20261029-235959.jsonl.gz");
        assert!(valid_name(&made.name));
        let mut text = String::new();
        GzDecoder::new(File::open(folder.join(&made.name)).unwrap()).read_to_string(&mut text).unwrap();
        assert_eq!(serde_json::from_str::<Value>(text.lines().next().unwrap()).unwrap()["finstats_backup"], FORMAT);
        let _ = std::fs::remove_dir_all(tmp);
    }

    /// A backup's name is the moment in UTC, so the hour the clocks go back does not name two the same, and a backup is
    /// never written over another of the same name.
    #[test]
    fn a_backup_is_named_in_utc_and_never_written_over_another() {
        let before = jiff::Timestamp::now().strftime("%Y%m%d-%H%M").to_string();
        let name = new_name();
        let after = jiff::Timestamp::now().strftime("%Y%m%d-%H%M").to_string();
        assert!(name.contains(&before) || name.contains(&after), "{name} is not the time in UTC ({before})");
        let tmp = std::env::temp_dir().join(format!("finstats-backup-taken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let (part, path) = (tmp.join("x.part"), tmp.join("x"));
        std::fs::write(&path, b"an older backup").unwrap();
        std::fs::write(&part, b"a new one").unwrap();
        assert!(put_in_place(&part, &path).is_err(), "a backup was written over another");
        assert_eq!(std::fs::read(&path).unwrap(), b"an older backup");
        assert!(!part.exists());
        std::fs::write(&part, b"a new one").unwrap();
        put_in_place(&part, &tmp.join("y")).unwrap();
        assert_eq!((std::fs::read(tmp.join("y")).unwrap(), part.exists()), (b"a new one".to_vec(), false));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn only_finstats_own_backup_names_are_accepted() {
        assert!(valid_name("finstats-backup-20260920-031500.jsonl.gz"));
        assert!(valid_name(&new_name()));
        for bad in ["../finstats.db", "finstats-backup-20260920-031500.jsonl.gz/../../x", "finstats-backup-2026092-0315000.jsonl.gz", "finstats-backup-20260920-031500.jsonl", "finstats-backup-abcdefgh-ijklmn.jsonl.gz", ""] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    /// A folder of backups made a day apart, oldest first, named as FinStats names them.
    fn backups_on_disk(tag: &str, n: usize) -> (std::path::PathBuf, Vec<String>) {
        let dir = std::env::temp_dir().join(format!("finstats-backup-trash-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let names: Vec<String> = (0..n).map(|i| format!("{PREFIX}2026010{}-120000{SUFFIX}", i + 1)).collect();
        for (i, name) in names.iter().enumerate() {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_767_225_600 + i as u64 * 86_400)).unwrap();
        }
        (dir, names)
    }
    fn names_in(dir: &Path) -> Vec<String> {
        list(dir).iter().map(|b| b["name"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn a_backup_in_the_trash_cannot_be_used_does_not_count_and_comes_back() {
        let (dir, names) = backups_on_disk("use", 3);
        let deleted = move_to_trash(&dir, &names[2], 2_000_000_000).unwrap();
        assert_eq!(deleted, 2_000_000_000);
        // Gone from the backups: not listed, not the newest, not one of those kept, and its name in the trash is not one
        // anything that downloads or restores by name will take.
        assert_eq!(names_in(&dir), [names[1].clone(), names[0].clone()]);
        assert_eq!(newest_at(&dir), Some(1_767_225_600 + 86_400), "the backup in the trash still counts as the newest");
        let in_trash = format!("{}.2000000000", names[2]);
        assert!(trash_dir(&dir).join(&in_trash).exists());
        assert!(!valid_name(&in_trash), "a name in the trash can be downloaded or restored from");
        assert_eq!(prune(&dir, 1, &HashSet::new()), 1, "the one past what is kept, and not the trash");
        assert!(trash_dir(&dir).join(&in_trash).exists(), "pruning reached into the trash");
        // Listed in the trash, made when it was made: a rename keeps the file's own time.
        let t = trashed(&dir);
        assert_eq!(t.len(), 1);
        assert_eq!((t[0]["name"].as_str(), t[0]["created_at"].as_i64(), t[0]["deleted_at"].as_i64(), t[0]["purge_at"].as_i64()),
            (Some(names[2].as_str()), Some(1_767_225_600 + 2 * 86_400), Some(2_000_000_000), Some(2_000_000_000 + crate::trash::KEEP_S)));
        // Back.
        assert_eq!(take_out_of_trash(&dir, &names[2]).unwrap(), 2_000_000_000);
        assert_eq!(names_in(&dir), [names[2].clone(), names[1].clone()]);
        assert!(trashed(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A manager may write a backup by hand, but not push the administrator's out: five runs a minute apart pruned every
    /// restore point older than five minutes, for good. What a manager asked for is kept apart and pruned among itself.
    #[test]
    fn backups_a_manager_asked_for_never_push_out_the_others() {
        let (dir, names) = backups_on_disk("requested", 6);
        let requested: HashSet<String> = names[3..].iter().cloned().collect();
        assert_eq!(prune(&dir, 2, &requested), 2, "one of the older three and one of the newer three");
        assert_eq!(names_in(&dir), [names[5].clone(), names[4].clone(), names[2].clone(), names[1].clone()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_backup_comes_back_only_where_nothing_has_taken_its_name() {
        let (dir, names) = backups_on_disk("refuse", 2);
        assert!(matches!(move_to_trash(&dir, "../finstats.db", 1), Err(TrashError::NotABackup)));
        assert!(matches!(move_to_trash(&dir, &format!("{PREFIX}20990101-000000{SUFFIX}"), 1), Err(TrashError::NotFound)));
        assert!(matches!(take_out_of_trash(&dir, &names[0]), Err(TrashError::NotFound)), "a backup that is not in the trash");
        move_to_trash(&dir, &names[0], 100).unwrap();
        std::fs::write(dir.join(&names[0]), b"a newer file of that name").unwrap();
        assert!(matches!(take_out_of_trash(&dir, &names[0]), Err(TrashError::Taken)), "the file that took the name was overwritten");
        assert_eq!(std::fs::read(dir.join(&names[0])).unwrap(), b"a newer file of that name");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_backup_trash_is_emptied_after_thirty_days_and_touches_nothing_it_did_not_name() {
        let (dir, names) = backups_on_disk("purge", 1);
        move_to_trash(&dir, &names[0], 1_000_000).unwrap();
        // Things in the trash folder FinStats did not put there: never removed.
        std::fs::write(trash_dir(&dir).join("notes.txt"), b"mine").unwrap();
        std::fs::write(trash_dir(&dir).join("something.1"), b"mine too").unwrap();
        assert_eq!(purge_trashed(&dir, 1_000_000 + crate::trash::KEEP_S - 86_400), 0, "a day before the thirty were up");
        assert_eq!(purge_trashed(&dir, 1_000_000 + crate::trash::KEEP_S), 1);
        assert!(trashed(&dir).is_empty());
        assert!(trash_dir(&dir).join("notes.txt").exists() && trash_dir(&dir).join("something.1").exists(), "the purge removed a file it did not name");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_backup_killed_half_way_leaves_nothing_behind_once_the_next_one_is_written() {
        // Only one backup is ever written at a time, so a `.part` beside a new one is a backup that was killed:
        // on a big history that is gigabytes nobody will ever see, kept for good.
        let tmp = std::env::temp_dir().join(format!("finstats-backup-part-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("backups")).unwrap();
        let stale = tmp.join("backups").join("finstats-backup-20200101-000000.jsonl.gz.part");
        std::fs::write(&stale, b"half a backup").unwrap();
        std::fs::File::options().write(true).open(&stale).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
        // One still being written (`finstats backup` beside the server, or the other way round) is left to finish.
        let writing = tmp.join("backups").join("finstats-backup-20200101-000001.jsonl.gz.part");
        std::fs::write(&writing, b"half a backup, growing").unwrap();
        let unrelated = tmp.join("backups").join("notes.part");
        std::fs::write(&unrelated, b"somebody else's").unwrap();
        let db = Db::open(&tmp.join("finstats.db")).unwrap();
        export(&db, &tmp.join("backups"), None).unwrap();
        assert!(!stale.exists(), "the killed backup's partial file is still there");
        assert!(writing.exists(), "a backup still being written lost its file");
        assert!(unrelated.exists(), "a file FinStats did not name was removed");
        drop(db);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A backup is a whole history with addresses: only the user FinStats runs as may read it, whatever the umask.
    #[test]
    fn a_backup_and_its_folder_are_for_finstats_alone() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = std::env::temp_dir().join(format!("finstats-backup-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Db::open(&tmp.join("finstats.db")).unwrap();
        let made = export(&db, &dir(&tmp), None).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir(&tmp).join(&made.name)), 0o600);
        assert_eq!(mode(&dir(&tmp)), 0o700);
        drop(db);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// The trash travels: a play in it comes back in it, and goes thirty days after its own deletion, not after the
    /// restore. And a restore never takes a play out of the trash: the row already here keeps its own state.
    #[test]
    fn a_play_in_the_trash_is_restored_in_the_trash_and_a_restore_never_undeletes() {
        let tmp = std::env::temp_dir().join(format!("finstats-backup-trash-rows-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let source = Db::open(&tmp.join("source.db")).unwrap();
        source.conn().unwrap().execute_batch(
            "INSERT INTO playbacks(id, source, source_id, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, deleted_at) VALUES
               (1, 'jellystat', 'jellystat:kept',    '1:u1', 'alice', '1:i1', 'Big Buck Bunny', 'Movie', 1700001000, 1700001600, 600, NULL),
               (2, 'jellystat', 'jellystat:trashed', '1:u1', 'alice', '1:i2', 'Sintel',         'Movie', 1700005000, 1700005600, 600, 1700007000);",
        ).unwrap();
        let file = dir(&tmp).join(export(&source, &dir(&tmp), None).unwrap().name);
        // Here, the first play is in the trash already, and the backup has it in history.
        let target = Db::open(&tmp.join("target.db")).unwrap();
        target.conn().unwrap().execute_batch(
            "INSERT INTO playbacks(id, source, source_id, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, deleted_at) VALUES
               (40, 'jellystat', 'jellystat:kept', '1:u1', 'alice', '1:i1', 'Big Buck Bunny', 'Movie', 1700001000, 1700001600, 600, 1700009000);",
        ).unwrap();
        let r = restore(&target, &file, false, None).unwrap();
        assert_eq!((r.plays_imported, r.plays_skipped), (1, 1));
        let c = target.conn().unwrap();
        let state = |sid: &str| c.query_row("SELECT deleted_at FROM playbacks WHERE source_id = ?1", [sid], |r| r.get::<_, Option<i64>>(0)).unwrap();
        assert_eq!(state("jellystat:kept"), Some(1_700_009_000), "restoring a backup that had the play undeleted it");
        assert_eq!(state("jellystat:trashed"), Some(1_700_007_000), "a play in the trash came back out of it");
        assert_eq!(crate::trash::purge_plays(&c, 1_700_007_000 + crate::trash::KEEP_S - 1).unwrap(), 0);
        assert_eq!(crate::trash::purge_plays(&c, 1_700_007_000 + crate::trash::KEEP_S).unwrap(), 1, "thirty days after its own deletion, not after the restore");
        assert_eq!(state("jellystat:kept"), Some(1_700_009_000));
        drop(c);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A file upgraded or renamed since the backup has a new Jellyfin id, and re-linking moved its plays onto it. Restoring
    /// that backup matched them by their old title, found nothing, and doubled every one for good.
    #[test]
    fn a_backup_from_before_a_relink_restores_none_of_the_relinked_plays_twice() {
        let tmp = std::env::temp_dir().join(format!("finstats-backup-relinked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Db::open(&tmp.join("finstats.db")).unwrap();
        db.conn().unwrap().execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
               VALUES (1, 'live', '1:u1', 'alice', '1:old', 'Big Buck Bunny', 'Movie', 1700001000, 1700001600, 600);",
        ).unwrap();
        let file = dir(&tmp).join(export(&db, &dir(&tmp), None).unwrap().name);
        db.conn().unwrap().execute("UPDATE playbacks SET item_id = '1:new' WHERE id = 1", []).unwrap(); // what re-linking does
        let r = restore(&db, &file, false, None).unwrap();
        assert_eq!((r.plays_imported, r.plays_skipped), (0, 1));
        assert_eq!(db.conn().unwrap().query_row("SELECT COUNT(*) FROM playbacks", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        drop(db);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_backup_round_trips_and_restoring_twice_adds_nothing() {
        let tmp = std::env::temp_dir().join(format!("finstats-backup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let source = Db::open(&tmp.join("source.db")).unwrap();
        {
            let c = source.conn().unwrap();
            c.execute_batch(
                "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, remote_ip, active, group_id)
                   VALUES (7, 'live', '1:u1', 'alice', '1:i1', 'Big Buck Bunny', 'Movie', 1700001000, 1700001600, 600, '192.168.1.10', 1, 7),
                          (9, 'jellystat', '1:u2', 'bob', '1:i1', 'Big Buck Bunny', 'Movie', 1700001005, 1700001600, 590, '203.0.113.7', 0, 7);
                 UPDATE playbacks SET source_id = 'jellystat:abc' WHERE id = 9;
                 INSERT INTO playback_events(playback_id, at, kind, position_s) VALUES (7, 1000, 'start', 0), (7, 1300, 'pause', 300);
                 INSERT INTO manual_seen(user_id, item_id, created_at) VALUES ('1:u1', '1:e1', 5);
                 INSERT INTO user_permissions(user_id, permissions, updated_at) VALUES ('1:u2', '[\"see_everyone\"]', 5);
                 INSERT INTO settings(key, value) VALUES ('settings', '{\"min_play_s\": 42, \"home_addresses\": [\"203.0.113.7\"]}'), ('jellyfin_api_key', 'secret-key'), ('jellyfin_url', 'http://jellyfin.internal:8096'), ('device_id', 'secret-device');
                 INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES ('secret-session-hash', '1:u1', 'alice', 1, 1, 9999999999);
                 INSERT INTO services(kind, name, url, username, secret, created_at) VALUES ('sonarr', 'Sonarr', 'http://sonarr.internal:8989', 'secret-service-user', 'secret-service-key', 1);
                 INSERT INTO api_keys(token_hash, user_id, name, permissions, created_at) VALUES ('secret-key-hash', '1:u1', 'laptop', '[\"activity:read\"]', 1);
                 INSERT INTO audit(at, kind, user_id, user_name, target, detail) VALUES (5, 'setting_changed', '1:u1', 'alice', NULL, '{\"changed\":[{\"key\":\"min_play_s\"}]}');",
            )
            .unwrap();
        }
        let made = export(&source, &dir(&tmp), None).unwrap();
        assert_eq!((made.plays, made.rows), (2, 7), "the audit row travels; the key does not");
        let file = dir(&tmp).join(&made.name);
        let mut text = String::new();
        GzDecoder::new(File::open(&file).unwrap()).read_to_string(&mut text).unwrap();
        for secret in ["secret-key", "jellyfin.internal", "secret-device", "secret-session-hash", "secret-service-key", "secret-service-user", "sonarr.internal", "secret-key-hash"] {
            assert!(!text.contains(secret), "{secret} must never be in a backup");
        }

        let target = Db::open(&tmp.join("target.db")).unwrap();
        let first = restore(&target, &file, true, None).unwrap();
        assert_eq!((first.plays_imported, first.plays_skipped, first.events, first.settings_restored), (2, 0, 2, true));
        let again = restore(&target, &file, true, None).unwrap();
        assert_eq!((again.plays_imported, again.plays_skipped, again.events), (0, 2, 0));

        let c = target.conn().unwrap();
        let n = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(n("SELECT COUNT(*) FROM playbacks WHERE active = 1"), 0);
        // The timeline followed its play to the new id, and the home address made bob's play local.
        assert_eq!(n("SELECT COUNT(*) FROM playback_events e JOIN playbacks p ON p.id = e.playback_id WHERE p.user_id = '1:u1'"), 2);
        assert_eq!(n("SELECT is_local FROM playbacks WHERE user_id = '1:u2'"), 1);
        assert_eq!(n("SELECT COUNT(DISTINCT group_id) FROM playbacks WHERE group_id IS NOT NULL"), 1);
        assert_eq!(n("SELECT COUNT(*) FROM audit WHERE kind = 'setting_changed'"), 1, "restoring twice adds no audit rows");
        assert_eq!(n("SELECT COUNT(*) FROM api_keys"), 0, "a key never arrives with a backup");
        assert_eq!(n("SELECT COUNT(*) FROM user_permissions"), 0, "a grant past what everyone has here came with the backup");
        assert_eq!(Settings::load(&c).unwrap().min_play_s, 42);
        // A grant taken away since the backup was made stays taken away: last month's backup gave every one back.
        c.execute("INSERT INTO user_permissions(user_id, permissions, updated_at) VALUES ('1:u2', '[]', 6)", []).unwrap();
        restore(&target, &file, true, None).unwrap();
        let grants: String = c.query_row("SELECT permissions FROM user_permissions WHERE user_id = '1:u2'", [], |r| r.get(0)).unwrap();
        assert_eq!(grants, "[]", "a restore gave back a grant taken away");
        // It may still take one away, as a change in Settings would: a grant given since is not in the backup.
        c.execute("UPDATE user_permissions SET permissions = '[\"see_everyone\",\"manage\"]' WHERE user_id = '1:u2'", []).unwrap();
        restore(&target, &file, true, None).unwrap();
        let grants: String = c.query_row("SELECT permissions FROM user_permissions WHERE user_id = '1:u2'", [], |r| r.get(0)).unwrap();
        assert_eq!(grants, "[\"see_everyone\"]", "a restore narrows to what both say");

        // Without settings: history only.
        let plain = Db::open(&tmp.join("plain.db")).unwrap();
        let r = restore(&plain, &file, false, None).unwrap();
        assert!(!r.settings_restored);
        let c2 = plain.conn().unwrap();
        assert_eq!(c2.query_row("SELECT COUNT(*) FROM user_permissions", [], |r| r.get::<_, i64>(0)).unwrap(), 0);

        std::fs::write(tmp.join("not.jsonl"), "{\"hello\": 1}\n").unwrap();
        assert!(restore(&plain, &tmp.join("not.jsonl"), false, None).unwrap_err().to_string().contains("not a FinStats backup"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_watchlist_travels_and_is_merged_keeping_the_older_date() {
        let tmp = std::env::temp_dir().join(format!("finstats-watchlist-backup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let source = Db::open(&tmp.join("source.db")).unwrap();
        source.conn().unwrap().execute_batch(
            "INSERT INTO watchlist(id, user_id, kind, item_id, tmdb_id, title, year, added_at) VALUES (1, '1:u1', 'Movie', '1:i1', '10378', 'Big Buck Bunny', 2008, 50);
             INSERT INTO watchlist(id, user_id, kind, tvdb_id, title, added_at) VALUES (2, '1:u1', 'Series', '380002', 'Nightfall Bay', 60);
             INSERT INTO watchlist(id, user_id, kind, imdb_id, title, added_at) VALUES (3, '1:u2', 'Movie', 'tt1727587', 'Sintel', 70);",
        ).unwrap();
        let made = export(&source, &dir(&tmp), None).unwrap();
        let file = dir(&tmp).join(&made.name);

        let target = Db::open(&tmp.join("target.db")).unwrap();
        // Here already: the same film, put on the list later, by its id alone.
        target.conn().unwrap().execute_batch("INSERT INTO watchlist(id, user_id, kind, tmdb_id, title, added_at) VALUES (1, '1:u1', 'Movie', '10378', 'Big Buck Bunny', 80);").unwrap();
        restore(&target, &file, false, None).unwrap();
        restore(&target, &file, false, None).unwrap();
        let c = target.conn().unwrap();
        let rows: Vec<(String, String, i64)> = c.prepare("SELECT user_id, title, added_at FROM watchlist ORDER BY user_id, added_at").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(rows, [("1:u1".into(), "Big Buck Bunny".into(), 50), ("1:u1".into(), "Nightfall Bay".into(), 60), ("1:u2".into(), "Sintel".into(), 70)],
            "one entry per title and person, with the older date; twice is once");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Where the owner located a title is theirs and not Jellyfin's to give back: it travels with a backup, and the plays
    /// it is about are attached by it as they are restored.
    #[test]
    fn where_a_title_was_located_travels_and_attaches_what_is_restored() {
        let tmp = std::env::temp_dir().join(format!("finstats-located-backup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let source = Db::open(&tmp.join("source.db")).unwrap();
        source.conn().unwrap().execute_batch(
            "INSERT INTO located(from_id, to_id, at, by) VALUES ('1:plex:5', '1:empire', 100, '1:u1');
             INSERT INTO playbacks(source, source_id, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
               VALUES ('tautulli', 'tautulli:1', '1:u1', 'alice', '1:plex:5', 'Star Wars: Episode V - The Empire Strikes Back (1980)', 'Movie', 1700001000, 1700002000, 1000);",
        ).unwrap();
        let made = export(&source, &dir(&tmp), None).unwrap();
        let target = Db::open(&tmp.join("target.db")).unwrap();
        target.conn().unwrap().execute_batch("INSERT INTO items(id, type, name, production_year, updated_at) VALUES ('1:empire', 'Movie', 'The Empire Strikes Back', 1980, 1)").unwrap();
        restore(&target, &dir(&tmp).join(&made.name), false, None).unwrap();
        let c = target.conn().unwrap();
        let to: String = c.query_row("SELECT to_id FROM located WHERE from_id = '1:plex:5'", [], |r| r.get(0)).unwrap();
        let at: String = c.query_row("SELECT item_id FROM playbacks WHERE source_id = 'tautulli:1'", [], |r| r.get(0)).unwrap();
        assert_eq!((to.as_str(), at.as_str()), ("1:empire", "1:empire"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A finding set aside in Library health is the owner's decision and travels; the findings themselves are worked out
    /// again from the library and do not. A dismissal this database already has for the same finding stands.
    #[test]
    fn a_dismissed_finding_travels_and_the_findings_do_not() {
        let tmp = std::env::temp_dir().join(format!("finstats-health-backup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let source = Db::open(&tmp.join("source.db")).unwrap();
        source.conn().unwrap().execute_batch(
            "INSERT INTO health_dismissed(key, fingerprint, note, at, by) VALUES ('copies:1:bbb', 'f1', 'the 4K one stays', 100, 'alice'), ('gap:1:lo:1', 'f2', NULL, 100, 'alice');
             INSERT INTO health_findings(key, kind, item_id, title, evidence, fingerprint, found_at) VALUES ('copies:1:bbb', 'copies', '1:bbb', 'Big Buck Bunny', '{}', 'f1', 100);",
        ).unwrap();
        let made = export(&source, &dir(&tmp), None).unwrap();
        let target = Db::open(&tmp.join("target.db")).unwrap();
        target.conn().unwrap().execute_batch("INSERT INTO health_dismissed(key, fingerprint, note, at, by) VALUES ('gap:1:lo:1', 'f9', 'mine', 200, 'bob')").unwrap();
        restore(&target, &dir(&tmp).join(&made.name), false, None).unwrap();
        let c = target.conn().unwrap();
        let rows: Vec<(String, String, Option<String>)> =
            c.prepare("SELECT key, fingerprint, note FROM health_dismissed ORDER BY key").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(rows, [("copies:1:bbb".into(), "f1".into(), Some("the 4K one stays".into())), ("gap:1:lo:1".into(), "f9".into(), Some("mine".into()))]);
        let findings: i64 = c.query_row("SELECT COUNT(*) FROM health_findings", [], |r| r.get(0)).unwrap();
        assert_eq!(findings, 0, "findings come from the library, not from a file");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// How FinStats looks to a person is theirs, and Jellyfin cannot give it back: it travels. A look this database already
    /// has for the same person stands.
    #[test]
    fn a_person_s_look_travels_and_one_already_here_stands() {
        let tmp = std::env::temp_dir().join(format!("finstats-appearance-backup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let source = Db::open(&tmp.join("source.db")).unwrap();
        source.conn().unwrap().execute_batch("INSERT INTO appearance(user_id, finui_preset, updated_at) VALUES ('1:alice', '0101', 100), ('1:bob', '02', 100);").unwrap();
        let made = export(&source, &dir(&tmp), None).unwrap();
        let target = Db::open(&tmp.join("target.db")).unwrap();
        target.conn().unwrap().execute_batch("INSERT INTO appearance(user_id, finui_preset, updated_at) VALUES ('1:bob', '0001', 200)").unwrap();
        restore(&target, &dir(&tmp).join(&made.name), false, None).unwrap();
        let c = target.conn().unwrap();
        let rows: Vec<(String, String)> = c.prepare("SELECT user_id, finui_preset FROM appearance ORDER BY user_id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(rows, [("1:alice".into(), "0101".into()), ("1:bob".into(), "0001".into())]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A template of one's own for API keys is a person's, and Jellyfin cannot give it back. Its number means nothing in
    /// another database: one of the same name this database already has stands, and twice is once.
    #[test]
    fn a_key_template_travels_by_its_name_and_one_already_here_stands() {
        let tmp = std::env::temp_dir().join(format!("finstats-key-templates-backup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let source = Db::open(&tmp.join("source.db")).unwrap();
        source.conn().unwrap().execute_batch(
            r#"INSERT INTO key_templates(id, user_id, name, permissions, everyone, created_at) VALUES (1, '1:alice', 'Dashboards', '["activity:read"]', 1, 100), (2, '1:bob', 'Scripts', '["tasks:edit"]', 0, 100);"#,
        ).unwrap();
        let made = export(&source, &dir(&tmp), None).unwrap();
        let target = Db::open(&tmp.join("target.db")).unwrap();
        target.conn().unwrap().execute_batch(r#"INSERT INTO key_templates(id, user_id, name, permissions, everyone, created_at) VALUES (1, '1:bob', 'Scripts', '["recap:read"]', 0, 200), (2, '1:carol', 'Mine', '[]', 0, 200)"#).unwrap();
        for _ in 0..2 {
            restore(&target, &dir(&tmp).join(&made.name), false, None).unwrap();
        }
        let c = target.conn().unwrap();
        let rows: Vec<(String, String, String)> = c.prepare("SELECT user_id, name, permissions FROM key_templates ORDER BY user_id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(rows, [("1:alice".into(), "Dashboards".into(), r#"["activity:read"]"#.into()), ("1:bob".into(), "Scripts".into(), r#"["recap:read"]"#.into()), ("1:carol".into(), "Mine".into(), "[]".into())]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Being welcomed is a person's, once, and Jellyfin cannot give it back: a restored install does not ask everybody
    /// again. A welcome this database already has stands.
    #[test]
    fn a_welcome_travels_and_one_already_here_stands() {
        let tmp = std::env::temp_dir().join(format!("finstats-welcomed-backup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let source = Db::open(&tmp.join("source.db")).unwrap();
        source.conn().unwrap().execute_batch("INSERT INTO welcomed(user_id, at) VALUES ('1:alice', 100), ('1:bob', 100);").unwrap();
        let made = export(&source, &dir(&tmp), None).unwrap();
        let target = Db::open(&tmp.join("target.db")).unwrap();
        target.conn().unwrap().execute_batch("INSERT INTO welcomed(user_id, at) VALUES ('1:bob', 50)").unwrap();
        restore(&target, &dir(&tmp).join(&made.name), false, None).unwrap();
        let c = target.conn().unwrap();
        let rows: Vec<(String, i64)> = c.prepare("SELECT user_id, at FROM welcomed ORDER BY user_id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(rows, [("1:alice".into(), 100), ("1:bob".into(), 50)]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Settings this version cannot read are not restored: reading them as "all defaults" would quietly
    /// reset every setting the install has.
    #[test]
    fn settings_that_cannot_be_read_leave_the_install_s_own_alone() {
        let tmp = std::env::temp_dir().join(format!("finstats-bad-settings-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let target = Db::open(&tmp.join("target.db")).unwrap();
        db::set_setting(&target.conn().unwrap(), "settings", &serde_json::to_string(&Settings { min_play_s: 42, ..Settings::default() }).unwrap()).unwrap();
        let file = tmp.join("backup.jsonl");
        let lines = [
            json!({ "finstats_backup": FORMAT, "app_version": "2.0.1" }),
            json!({ "t": "settings", "r": { "key": "settings", "value": r#"{"min_play_s":"soon"}"# } }),
        ];
        std::fs::write(&file, lines.iter().map(|l| l.to_string() + "\n").collect::<String>()).unwrap();
        let r = restore(&target, &file, true, None).unwrap();
        assert!(!r.settings_restored);
        assert_eq!(Settings::load(&target.conn().unwrap()).unwrap().min_play_s, 42);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A database of its own and a backup file of the given lines beside it.
    fn restoring(name: &str, lines: &[Value]) -> (std::path::PathBuf, Db, std::path::PathBuf) {
        let tmp = std::env::temp_dir().join(format!("finstats-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let target = Db::open(&tmp.join("target.db")).unwrap();
        db::set_setting(&target.conn().unwrap(), "settings", &serde_json::to_string(&Settings { min_play_s: 42, ..Settings::default() }).unwrap()).unwrap();
        let file = tmp.join("backup.jsonl");
        std::fs::write(&file, lines.iter().map(|l| l.to_string() + "\n").collect::<String>()).unwrap();
        (tmp, target, file)
    }
    /// A backup written before ids carried their server (format 1) names everybody and every title as the first server
    /// did. Restored, its rows are the first server's: they meet what is here already, and nothing comes in twice.
    #[test]
    fn a_backup_from_before_ids_carried_their_server_is_restored_under_the_first() {
        let now = db::now();
        let play = |id: i64, source: &str, source_id: Value, user: &str, item: &str, at: i64| json!({ "t": "playbacks", "r": { "id": id, "source": source, "source_id": source_id,
            "user_id": user, "user_name": "alice", "item_id": item, "item_name": "Big Buck Bunny", "item_type": "Movie", "series_id": Value::Null, "library_id": "films",
            "started_at": now - 90_000 + at, "ended_at": now - 89_400 + at, "duration_s": 600, "active": 0 } });
        let lines = [
            json!({ "finstats_backup": 1, "app_version": "2.4.1" }),
            play(1, "live", Value::Null, "9a3f0c52", "c41d77aa", 0),
            play(2, "jellystat", json!("jellystat:0004d0b5"), "9a3f0c52", "c41d77aa", 3600),
            play(3, "tautulli", json!("tautulli:482:9a3f0c52:17"), "9a3f0c52", "plex:12", 7200),
            json!({ "t": "manual_seen", "r": { "user_id": "9a3f0c52", "item_id": "e101", "created_at": 5 } }),
            json!({ "t": "devices", "r": { "device_id": "tv-1", "user_id": "9a3f0c52", "device_name": "TV", "first_seen": now - 100, "last_seen": now - 50 } }),
            json!({ "t": "server_events", "r": { "id": 8841, "date": now - 100, "name": "alice signed in", "user_id": "9a3f0c52", "item_id": Value::Null } }),
            json!({ "t": "security_alerts", "r": { "id": 3, "kind": "new_country", "severity": "medium", "user_id": "9a3f0c52", "user_name": "alice", "at": now - 100,
                "dedupe": "country:9a3f0c52:FR", "details": "{}", "created_at": now - 100, "muted": 0 } }),
            json!({ "t": "audit", "r": { "id": 9, "at": now - 100, "kind": "permissions_changed", "user_id": "9a3f0c52", "target": "e07b91d4", "detail": "{\"permissions\":[]}", "outcome": "ok" } }),
            json!({ "t": "watchlist", "r": { "id": 4, "user_id": "9a3f0c52", "kind": "Movie", "item_id": "c41d77aa", "title": "Big Buck Bunny", "added_at": now - 100, "missing": 0 } }),
            json!({ "t": "located", "r": { "from_id": "plex:12", "to_id": "c41d77aa", "at": now - 100, "by": "9a3f0c52" } }),
            json!({ "t": "health_dismissed", "r": { "key": "gap:5e01:2", "fingerprint": "f1", "at": now - 100, "by": "alice" } }),
            json!({ "t": "appearance", "r": { "user_id": "9a3f0c52", "finui_preset": "preset", "updated_at": now - 100 } }),
            json!({ "t": "welcomed", "r": { "user_id": "9a3f0c52", "at": now - 100 } }),
            json!({ "t": "key_templates", "r": { "id": 2, "user_id": "9a3f0c52", "name": "Reader", "permissions": "[]", "everyone": 0, "created_at": now - 100 } }),
        ];
        let (tmp, target, file) = restoring("backup-before-servers", &lines);
        // The library has the title the owner's choice points at, and one play of the backup is here already, as 2.5 keeps it.
        target.conn().unwrap().execute_batch(&format!(
            "INSERT INTO items(id, type, name, updated_at) VALUES ('1:c41d77aa', 'Movie', 'Big Buck Bunny', 1);
             INSERT INTO playbacks(source, source_id, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
               VALUES ('jellystat', 'jellystat:0004d0b5', '1:9a3f0c52', 'alice', '1:c41d77aa', 'Big Buck Bunny', 'Movie', {}, {}, 600);",
            now - 90_000 + 3600, now - 89_400 + 3600
        )).unwrap();
        let r = restore(&target, &file, false, None).unwrap();
        assert_eq!((r.plays_imported, r.plays_skipped), (2, 1), "the play that was here is met, not doubled");
        let c = target.conn().unwrap();
        let all = |sql: &str| -> Vec<String> { c.prepare(sql).unwrap().query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect() };
        assert_eq!(all("SELECT user_id || '|' || item_id || '|' || COALESCE(library_id, '-') || '|' || source_id FROM playbacks ORDER BY started_at"), [
            format!("1:9a3f0c52|1:c41d77aa|1:films|restored:1:9a3f0c52:{}:{}", now - 90_000, now - 89_400),
            "1:9a3f0c52|1:c41d77aa|-|jellystat:0004d0b5".to_string(),
            // The Plex play is on the title the same file says its stand-in is (`located`, below), found under its new id.
            "1:9a3f0c52|1:c41d77aa|1:films|tautulli:482:1:9a3f0c52:17".to_string(),
        ]);
        assert_eq!(all("SELECT user_id || '|' || item_id FROM manual_seen"), ["1:9a3f0c52|1:e101"]);
        assert_eq!(all("SELECT device_id || '|' || user_id FROM devices"), ["tv-1|1:9a3f0c52"]);
        assert_eq!(all("SELECT user_id FROM server_events"), ["1:9a3f0c52"]);
        assert_eq!(all("SELECT user_id || '|' || dedupe FROM security_alerts"), ["1:9a3f0c52|country:1:9a3f0c52:FR"]);
        assert_eq!(all("SELECT user_id || '|' || target FROM audit WHERE kind = 'permissions_changed'"), ["1:9a3f0c52|1:e07b91d4"]);
        assert_eq!(all("SELECT user_id || '|' || item_id FROM watchlist"), ["1:9a3f0c52|1:c41d77aa"]);
        assert_eq!(all("SELECT from_id || '|' || to_id || '|' || by FROM located"), ["1:plex:12|1:c41d77aa|1:9a3f0c52"]);
        assert_eq!(all("SELECT key || '|' || by FROM health_dismissed"), ["gap:1:5e01:2|alice"]);
        assert_eq!(all("SELECT user_id FROM appearance UNION ALL SELECT user_id FROM welcomed UNION ALL SELECT user_id FROM key_templates"), ["1:9a3f0c52"; 3]);
        // The same file again: everything is here, under the same ids.
        let again = restore(&target, &file, false, None).unwrap();
        assert_eq!((again.plays_imported, again.other_rows), (0, 0), "a second restore of an old backup brought {again:?}");
        assert_eq!(crate::servers::without_a_server(&c, 1).unwrap(), vec![]);
        drop(c);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A backup this version writes says its ids carry their server (format 2), and they are taken as they are: read as
    /// an old one, every id would get a second server in front.
    #[test]
    fn a_backup_says_its_ids_carry_their_server_and_they_are_kept_as_written() {
        assert_eq!(FORMAT, 2);
        let now = db::now();
        let (tmp, target, file) = restoring("backup-with-servers", &[
            json!({ "finstats_backup": 2, "app_version": "2.5.0" }),
            json!({ "t": "playbacks", "r": { "id": 1, "source": "jellystat", "source_id": "jellystat:1", "user_id": "1:9a3f0c52", "user_name": "alice", "item_id": "1:c41d77aa", "item_name": "Big Buck Bunny",
                "item_type": "Movie", "started_at": now - 9000, "ended_at": now - 8400, "duration_s": 600, "active": 0, "server_id": 1 } }),
            json!({ "t": "security_alerts", "r": { "id": 3, "kind": "new_country", "severity": "medium", "user_id": "1:9a3f0c52", "user_name": "alice", "at": now - 100,
                "dedupe": "country:1:9a3f0c52:FR", "details": "{}", "created_at": now - 100, "muted": 0 } }),
        ]);
        assert_eq!(restore(&target, &file, false, None).unwrap().plays_imported, 1, "a play's server is worked out from its ids, never written");
        let c = target.conn().unwrap();
        let row: (String, String, i64) = c.query_row("SELECT user_id, item_id, server_id FROM playbacks", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(row, ("1:9a3f0c52".into(), "1:c41d77aa".into(), 1));
        assert_eq!(c.query_row("SELECT dedupe FROM security_alerts", [], |r| r.get::<_, String>(0)).unwrap(), "country:1:9a3f0c52:FR");
        drop(c);
        // What this version exports says so in its first line, with the server its ids are counted from.
        let made = export(&target, &tmp.join("out"), None).unwrap();
        let mut first = String::new();
        std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(std::fs::File::open(tmp.join("out").join(&made.name)).unwrap()), &mut first).unwrap();
        let header: Value = serde_json::from_str(first.lines().next().unwrap()).unwrap();
        assert_eq!((header["finstats_backup"].as_i64(), header["servers"][0]["id"].as_i64(), header["servers"][0]["name"].as_str()), (Some(2), Some(1), Some("Jellyfin")));
        assert!(header["servers"][0].get("url").is_none() && !first.lines().next().unwrap().contains("192.168"), "a server's address is never in a backup");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Theme media (2.5.1) travels with its mark. A backup from before it knows no mark, and its plays are judged as
    /// migration 48 judged the ones it found; one made since says on every play what it is, and is taken as it says.
    #[test]
    fn theme_media_is_marked_in_a_backup_from_before_the_mark_and_kept_as_marked_in_one_since() {
        let now = db::now();
        let play = |n: i64, name: &str, kind: &str, runtime: i64, extra: Option<Option<&str>>| {
            let mut r = json!({ "id": n, "source": "live", "user_id": "1:9a3f0c52", "user_name": "alice", "item_id": format!("1:{n:08x}"), "item_name": name,
                "item_type": kind, "runtime_s": runtime, "started_at": now - 9000 + n * 1000, "ended_at": now - 8990 + n * 1000, "duration_s": 10, "active": 0 });
            if let Some(extra) = extra {
                r["extra_type"] = json!(extra);
            }
            json!({ "t": "playbacks", "r": r })
        };
        let marks = |target: &Db| -> Vec<(String, Option<String>)> {
            let c = target.conn().unwrap();
            c.prepare("SELECT item_name, extra_type FROM playbacks ORDER BY started_at").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
        };

        let (tmp, target, file) = restoring("backup-before-theme-media", &[
            json!({ "finstats_backup": 2, "app_version": "2.5.0" }),
            play(1, "Theme Song", "Audio", 30, None),
            play(2, "Big Buck Bunny", "Movie", 600, None),
        ]);
        assert_eq!(restore(&target, &file, false, None).unwrap().plays_imported, 2);
        assert_eq!(marks(&target), [("Theme Song".into(), Some("ThemeSong".into())), ("Big Buck Bunny".into(), None)]);
        let made = export(&target, &tmp.join("out"), None).unwrap();
        let mut text = String::new();
        std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(std::fs::File::open(tmp.join("out").join(&made.name)).unwrap()), &mut text).unwrap();
        assert!(text.contains(r#""extra_type":"ThemeSong""#) && text.contains(r#""extra_type":null"#), "a backup says what each play is");
        let _ = std::fs::remove_dir_all(&tmp);

        let (tmp, target, file) = restoring("backup-since-theme-media", &[
            json!({ "finstats_backup": 2, "app_version": "2.5.1" }),
            play(1, "Opening", "Audio", 30, Some(None)),
            play(2, "Backdrop", "Video", 30, Some(Some("ThemeVideo"))),
        ]);
        assert_eq!(restore(&target, &file, false, None).unwrap().plays_imported, 2);
        assert_eq!(marks(&target), [("Opening".into(), None), ("Backdrop".into(), Some("ThemeVideo".into()))], "a song played before the library read that holds it is a song");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A file that says its ids carry their server is held to it before anything is restored: an id with no server, or
    /// with one FinStats does not follow, is not something FinStats wrote, and kept as written it would be history
    /// that belongs to nobody.
    #[test]
    fn a_backup_whose_ids_are_not_the_servers_it_says_is_refused_whole() {
        let now = db::now();
        let play = |user: &str, item: &str, n: i64| {
            json!({ "t": "playbacks", "r": { "id": n, "source": "jellystat", "source_id": format!("jellystat:{n}"), "user_id": user, "user_name": "alice", "item_id": item,
                "item_name": "Big Buck Bunny", "item_type": "Movie", "started_at": now - 9000 - n, "ended_at": now - 8400 - n, "duration_s": 600, "active": 0 } })
        };
        for (what, rows) in [
            ("an id without a server", vec![play("1:9a3f0c52", "1:c41d77aa", 1), play("9a3f0c52", "1:c41d77aa", 2)]),
            ("an id of a server that is not followed", vec![play("1:9a3f0c52", "1:c41d77aa", 1), play("1:9a3f0c52", "2:c41d77aa", 2)]),
            ("a mark on a title without a server", vec![play("1:9a3f0c52", "1:c41d77aa", 1), json!({ "t": "manual_seen", "r": { "user_id": "9a3f0c52", "item_id": "c41d77aa", "seen": 1, "at": now } })]),
        ] {
            let mut lines = vec![json!({ "finstats_backup": 2, "app_version": "2.5.0" })];
            lines.extend(rows);
            let (tmp, target, file) = restoring("backup-odd-ids", &lines);
            assert!(restore(&target, &file, false, None).is_err(), "{what}: the file was restored");
            let c = target.conn().unwrap();
            assert_eq!(c.query_row("SELECT COUNT(*) FROM playbacks", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "{what}: a play before it was kept");
            assert_eq!(c.query_row("SELECT COUNT(*) FROM manual_seen", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "{what}");
            drop(c);
            let _ = std::fs::remove_dir_all(&tmp);
        }
    }

    fn a_play() -> Value {
        json!({ "t": "playbacks", "r": { "id": 1, "source": "live", "user_id": "1:u1", "user_name": "alice", "item_id": "1:i1", "item_name": "Big Buck Bunny",
            "item_type": "Movie", "started_at": 1_700_001_000i64, "ended_at": 1_700_001_600i64, "duration_s": 600, "active": 0 } })
    }
    fn plays(db: &Db) -> i64 {
        db.conn().unwrap().query_row("SELECT COUNT(*) FROM playbacks", [], |r| r.get(0)).unwrap()
    }

    /// A restore switches on no connection to the outside this install has off, and never keeps fewer backups or writes
    /// them less often than it does: `backup_keep: 1` in a file pruned every other backup at the next run.
    #[test]
    fn a_restore_neither_reaches_out_nor_keeps_fewer_backups_than_here() {
        let here = Settings { public_ip_lookup: false, geoip_download: false, backup_keep: 10, backup_every_d: 1, ..Settings::default() };
        let theirs = Settings { public_ip_lookup: true, geoip_download: true, backup_keep: 1, backup_every_d: 30, ..Settings::default() };
        let got = narrow_settings(&here, theirs);
        assert_eq!((got.public_ip_lookup, got.geoip_download), (false, false));
        assert_eq!((got.backup_keep, got.backup_every_d), (10, 1));
        let off = Settings { backup_every_d: 0, ..here.clone() };
        assert_eq!(narrow_settings(&off, Settings { backup_every_d: 7, ..Settings::default() }).backup_every_d, 7, "off here, the backup's own schedule is more");
        assert_eq!(narrow_settings(&here, Settings { backup_every_d: 0, ..Settings::default() }).backup_every_d, 1, "off in the file is less");
        let on = Settings { public_ip_lookup: true, geoip_download: true, backup_keep: 3, ..Settings::default() };
        let got = narrow_settings(&on, Settings { public_ip_lookup: true, geoip_download: false, backup_keep: 20, ..Settings::default() });
        assert_eq!((got.public_ip_lookup, got.geoip_download, got.backup_keep), (true, false, 20), "what both have on, and more kept is the file's");
    }

    /// The jobs that reach out, write the backups or watch over access keep this install's triggers through a restore:
    /// the switches were narrowed, but a backup's own schedules stopped the backups and started the location download.
    #[test]
    fn a_restore_keeps_this_install_s_schedules_for_what_reaches_out_or_watches() {
        use crate::schedule::{Trigger, When};
        let daily = vec![Trigger::new(When::Daily { at_min: 120 })];
        let here = Settings { schedules: [("sync_users".to_string(), daily.clone())].into(), ..Settings::default() };
        let mut theirs = Settings::default();
        for job in ["backup", "sync_users", "sync_events"] {
            theirs.schedules.insert(job.into(), vec![]);
        }
        theirs.schedules.insert("geoip".into(), vec![Trigger::new(When::Interval { every_s: 3600 })]);
        theirs.schedules.insert("sync_libraries".into(), daily.clone());
        let got = narrow_settings(&here, theirs);
        assert_eq!(got.schedules.get("sync_users"), Some(&daily), "this install's own list stands");
        for job in ["backup", "geoip", "sync_events"] {
            assert_eq!(got.schedules.get(job), None, "{job}: the file's list replaced this install's defaults");
        }
        assert!(crate::schedule::effective("geoip", &got).is_empty(), "the download was switched on");
        assert!(!crate::schedule::effective("backup", &got).is_empty(), "the backups were stopped");
        assert_eq!(got.schedules.get("sync_libraries"), Some(&daily), "an ordinary job's schedule is the backup's");
    }

    /// Settings brought back from a backup never open FinStats wider than it is: who may sign in, what everyone may see
    /// and whether anything may be read without an account are narrowed to what both say, and the addresses FinStats
    /// sends people to stay this install's unless it has none. Everything else is the backup's.
    #[test]
    fn restored_settings_never_open_finstats_wider_than_it_is() {
        let here = Settings { allow_user_login: false, default_permissions: vec!["sign_in".into(), "see_network".into()], public_profiles: true,
            public_url: "https://stats.example.net".into(), ..Settings::default() };
        let theirs = Settings { allow_user_login: true, default_permissions: vec!["sign_in".into(), "manage".into(), "see_everyone".into()], public_profiles: false,
            public_url: "https://elsewhere.example".into(), jellyfin_public_url: "https://jellyfin.example.net".into(), min_play_s: 42, ..Settings::default() };
        let got = narrow_settings(&here, theirs);
        assert_eq!((got.allow_user_login, got.default_permissions, got.public_profiles), (false, vec!["sign_in".to_string()], false));
        assert_eq!((got.public_url.as_str(), got.jellyfin_public_url.as_str()), ("https://stats.example.net", "https://jellyfin.example.net"), "an address here was replaced, or none here was not filled");
        assert_eq!(got.min_play_s, 42, "the rest is the backup's");
        let open = Settings { allow_user_login: true, public_profiles: true, ..Settings::default() };
        let got = narrow_settings(&open, Settings { allow_user_login: true, public_profiles: true, ..Settings::default() });
        assert!(got.allow_user_login && got.public_profiles, "what both say stays");
    }

    /// With settings, a person with grants here keeps those the backup also has; a person without any gets nothing past
    /// what everyone is given anyway. By default nobody has a row of their own, so a crafted backup granted anybody
    /// everything. Names FinStats does not grant are dropped.
    #[test]
    fn restored_grants_never_give_anybody_more_than_they_have() {
        let backup_settings = Settings { default_permissions: vec!["sign_in".into(), "manage".into()], ..Settings::default() };
        let grant = |user: &str, perms: &str| json!({ "t": "user_permissions", "r": { "user_id": user, "permissions": perms, "updated_at": 5 } });
        let (tmp, target, file) = restoring("backup-grants", &[
            json!({ "finstats_backup": FORMAT, "app_version": "2.3.1" }),
            json!({ "t": "settings", "r": { "key": "settings", "value": serde_json::to_string(&backup_settings).unwrap() } }),
            grant("1:u-row", r#"["see_everyone","manage"]"#),
            grant("1:u-none", r#"["sign_in","manage","see_everyone","root"]"#),
        ]);
        let c = target.conn().unwrap();
        db::set_setting(&c, "settings", &serde_json::to_string(&Settings { default_permissions: vec!["sign_in".into()], ..Settings::default() }).unwrap()).unwrap();
        c.execute("INSERT INTO user_permissions(user_id, permissions, updated_at) VALUES ('1:u-row', '[\"see_everyone\",\"see_network\"]', 1)", []).unwrap();
        restore(&target, &file, true, None).unwrap();
        let grants: Vec<(String, String)> = c.prepare("SELECT user_id, permissions FROM user_permissions ORDER BY user_id").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(grants, [("1:u-none".to_string(), r#"["sign_in"]"#.to_string()), ("1:u-row".to_string(), r#"["see_everyone"]"#.to_string())]);
        assert_eq!(Settings::load(&c).unwrap().default_permissions, ["sign_in"]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A restore of the history alone changes nothing about what is watched over: no home address (it made an address's
    /// plays local and moved "home" there), no muted pair of places, no audit entry passed off as this install's own, no
    /// title located where the library has none, and no play or timeline past the bounds an import keeps.
    #[test]
    fn a_restore_of_the_history_alone_leaves_what_watches_over_it_alone() {
        let now = db::now();
        let play = |id: i64, started: i64, ended: i64| json!({ "t": "playbacks", "r": { "id": id, "source": "jellystat", "source_id": format!("jellystat:{id}"),
            "user_id": "1:u1", "user_name": "alice", "item_id": "1:i1", "item_name": "Big Buck Bunny", "item_type": "Movie", "started_at": started, "ended_at": ended, "duration_s": 600 } });
        let mut lines = vec![
            json!({ "finstats_backup": FORMAT, "app_version": "2.3.1" }),
            json!({ "t": "home_addresses", "r": { "ip": "203.0.113.7", "source": "lookup", "first_seen": now - 60, "last_seen": now - 60 } }),
            json!({ "t": "security_alerts", "r": { "id": 1, "kind": "impossible_travel", "severity": "high", "user_id": "1:u1", "user_name": "alice", "at": now - 60,
                "dedupe": "travel:1:u1:1", "details": "{}", "created_at": now - 60, "muted": 1 } }),
            json!({ "t": "audit", "r": { "id": 1, "at": now - 60, "kind": "permissions_changed", "user_id": "1:u1", "user_name": "alice", "target": "1:u2", "detail": "{\"granted\":[\"manage\"]}" } }),
            json!({ "t": "located", "r": { "from_id": "1:plex:1", "to_id": "1:not-in-the-library", "at": now - 60, "by": "1:u1" } }),
            json!({ "t": "located", "r": { "from_id": "1:plex:2", "to_id": "1:empire", "at": now - 60, "by": "1:u1" } }),
            play(1, now - 7200, now - 6600),
            play(2, 0, 600),
            play(3, now - 600, 4_102_444_800),
            play(4, now - 3600, now - 7200),
        ];
        lines.extend((0..crate::playback::EVENTS_PER_PLAY as i64 + 5).map(|i| json!({ "t": "playback_events", "r": { "playback_id": 1, "at": now - 7200 + i, "kind": "pause", "position_s": i } })));
        let (tmp, target, file) = restoring("backup-security-state", &lines);
        let c = target.conn().unwrap();
        c.execute("INSERT INTO items(id, type, name, updated_at) VALUES ('1:empire', 'Movie', 'The Empire Strikes Back', 1)", []).unwrap();
        restore(&target, &file, false, None).unwrap();
        let n = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(n("SELECT COUNT(*) FROM home_addresses"), 0, "a home address came with the history");
        assert_eq!(n("SELECT COUNT(*) FROM security_alerts WHERE muted = 1"), 0, "a muted pair came with the history");
        assert_eq!(n("SELECT COUNT(*) FROM security_alerts"), 1, "the alert itself is history");
        assert_eq!(n("SELECT COUNT(*) FROM audit WHERE json_extract(detail, '$.restored_from') = '2.3.1' AND json_extract(detail, '$.granted[0]') = 'manage'"), 1, "an audit entry reads as this install's own");
        assert_eq!(n("SELECT COUNT(*) FROM located"), 1);
        assert_eq!(n("SELECT COUNT(*) FROM located WHERE to_id = '1:empire'"), 1);
        assert_eq!(n("SELECT COUNT(*) FROM playbacks"), 1, "a play from no real time came back");
        assert_eq!(n("SELECT COUNT(*) FROM playback_events"), crate::playback::EVENTS_PER_PLAY as i64);
        // Nor past it when the file is restored again: what the play has here counts.
        restore(&target, &file, false, None).unwrap();
        assert_eq!(n("SELECT COUNT(*) FROM playback_events"), crate::playback::EVENTS_PER_PLAY as i64);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A restore stopped part way has written plays whose timelines come later in the file. Run again, it knows those plays
    /// as its own and brings their timelines: every play was "already here", and its timeline was dropped for good.
    /// Twice is still once, and a play this install saw itself keeps its own timeline.
    #[test]
    fn a_restore_cut_short_brings_its_timelines_when_run_again() {
        let event = |play: i64, at: i64, kind: &str, position: i64| json!({ "t": "playback_events", "r": { "id": at, "playback_id": play, "at": at, "kind": kind, "position_s": position } });
        let header = json!({ "finstats_backup": FORMAT, "app_version": "2.4.1" });
        let mut seen_here = a_play();
        seen_here["r"]["id"] = json!(2);
        seen_here["r"]["started_at"] = json!(1_700_009_000i64);
        seen_here["r"]["ended_at"] = json!(1_700_009_600i64);
        let whole = [header.clone(), a_play(), seen_here, event(1, 1_700_001_100, "pause", 100), event(1, 1_700_001_200, "unpause", 100), event(2, 1_700_009_100, "pause", 100)];
        // What was written when it stopped: the first play, and nothing of any timeline.
        let (tmp, target, file) = restoring("backup-cut-short", &[header, a_play()]);
        let c = target.conn().unwrap();
        // The second play is one this install recorded itself, with the timeline it kept of it.
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
               VALUES (50, 'live', '1:u1', 'alice', '1:i1', 'Big Buck Bunny', 'Movie', 1700009000, 1700009600, 600);
             INSERT INTO playback_events(playback_id, at, kind, position_s) VALUES (50, 1700009300, 'seek', 300);",
        )
        .unwrap();
        restore(&target, &file, false, None).unwrap();
        let events = |of: &str| -> Vec<(i64, String)> {
            let mut q = c.prepare(&format!("SELECT e.at, e.kind FROM playback_events e JOIN playbacks p ON p.id = e.playback_id WHERE {of} ORDER BY e.id")).unwrap();
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<crate::db::rusqlite::Result<_>>().unwrap()
        };
        assert_eq!((plays(&target), events("1 = 1").len()), (2, 1));

        std::fs::write(&file, whole.iter().map(|l| l.to_string() + "\n").collect::<String>()).unwrap();
        let again = restore(&target, &file, false, None).unwrap();
        let restored = vec![(1_700_001_100, "pause".to_string()), (1_700_001_200, "unpause".to_string())];
        assert_eq!(events("p.source_id IS NOT NULL"), restored, "the timeline of a play the first run wrote never came");
        assert_eq!((again.plays_imported, again.plays_skipped, again.events), (0, 2, 2));
        assert_eq!(events("p.source_id IS NULL"), vec![(1_700_009_300, "seek".to_string())], "a play seen here was given the file's timeline");

        let third = restore(&target, &file, false, None).unwrap();
        assert_eq!(events("p.source_id IS NOT NULL"), restored, "twice is not once");
        assert_eq!((plays(&target), third.events), (2, 0));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// No play is restored with more timeline than the collector keeps of one, however the file orders its rows: two
    /// plays' timelines row about, each is counted for itself.
    #[test]
    fn timelines_told_row_about_are_each_kept_to_what_one_play_holds() {
        let most = crate::playback::EVENTS_PER_PLAY as i64;
        let mut second = a_play();
        second["r"]["id"] = json!(2);
        second["r"]["user_id"] = json!("1:u2");
        let mut lines = vec![json!({ "finstats_backup": FORMAT, "app_version": "2.4.1" }), a_play(), second];
        lines.extend((0..2 * (most + 3)).map(|i| json!({ "t": "playback_events", "r": { "playback_id": 1 + i % 2, "at": 1_700_001_000 + i / 2 % 600, "kind": "pause", "position_s": i / 2 } })));
        let (tmp, target, file) = restoring("backup-row-about", &lines);
        assert_eq!(restore(&target, &file, false, None).unwrap().events, 2 * most);
        let c = target.conn().unwrap();
        let kept: Vec<i64> = c.prepare("SELECT COUNT(*) FROM playback_events GROUP BY playback_id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(kept, [most, most]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Who watched together is worked out after the restore's last commit, and that can fail by itself (another writer
    /// holding the write lock past the wait). Everything restored is there all the same, and the restore says so.
    #[test]
    fn a_restore_that_is_committed_is_not_said_to_have_failed() {
        let (tmp, target, file) = restoring("backup-committed", &[json!({ "finstats_backup": FORMAT, "app_version": "2.4.1" }), a_play()]);
        db::regrouping_fails(&target.conn().unwrap());
        let res = restore(&target, &file, false, None).expect("a committed restore was said to have failed");
        assert_eq!((res.plays_imported, plays(&target)), (1, 3), "the play, beside the two that make regrouping fail");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A play FinStats saw itself counts for more than an imported one: its item's picture may be fetched, and it is
    /// never the one taken out as a duplicate. A restored play only says it was seen; it counts as imported, so a file
    /// cannot name an item of a library FinStats never reads, or put a title in somebody's history for good.
    #[test]
    fn a_restored_play_counts_as_imported_however_it_says_it_was_seen() {
        let now = db::now();
        let unknown = "1:0badc0de0badc0de0badc0de0badc0de";
        let (tmp, target, file) = restoring("backup-restored-live", &[
            json!({ "finstats_backup": FORMAT, "app_version": "2.3.1" }),
            json!({ "t": "playbacks", "r": { "id": 1, "source": "live", "user_id": "1:u1", "user_name": "alice", "item_id": unknown, "item_name": "Anything",
                "item_type": "Movie", "started_at": now - 7200, "ended_at": now - 6600, "duration_s": 600 } }),
            json!({ "t": "playbacks", "r": { "id": 2, "source": "live", "user_id": "1:u1", "user_name": "alice", "item_id": "1:i1", "item_name": "Big Buck Bunny",
                "item_type": "Movie", "started_at": now - 3600, "ended_at": now - 3000, "duration_s": 600 } }),
        ]);
        let c = target.conn().unwrap();
        // An import that holds the second play already, under the title it was renamed to.
        c.execute("INSERT INTO playbacks(source, source_id, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES ('jellystat', 'jellystat:1', '1:u1', 'alice', '1:i1', 'Big Buck Bunny', 'Movie', ?1, ?2, 600)",
            [now - 3590, now - 3000]).unwrap();
        c.execute("UPDATE playbacks SET item_id = '1:i0' WHERE source_id = 'jellystat:1'", []).unwrap();
        assert_eq!(restore(&target, &file, false, None).unwrap().plays_imported, 2);
        assert!(!crate::artwork::known(&c, crate::artwork::Picture::Primary, unknown).unwrap(), "a restored play opened the picture proxy");
        c.execute("UPDATE playbacks SET item_id = '1:i1' WHERE source_id = 'jellystat:1'", []).unwrap();
        assert_eq!(crate::playback::drop_relinked_duplicates(&c, 600, "1:i1").unwrap(), 1);
        let left: String = c.query_row("SELECT COALESCE(source_id, 'live') FROM playbacks WHERE item_id = '1:i1'", [], |r| r.get(0)).unwrap();
        assert_eq!(left, "jellystat:1", "the older import stands for the evening, not the restored row");
        assert_eq!(restore(&target, &file, false, None).unwrap().plays_imported, 0, "restoring again doubled a play");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A restored play's numbers are kept to what a play can hold: no more time watched or paused than it lasted, no
    /// place in it past a week, and no deletion in the future. Summed on every chart, one huge number overflowed.
    #[test]
    fn a_restored_play_s_numbers_are_kept_to_what_a_play_can_hold() {
        let now = db::now();
        let (tmp, target, file) = restoring("backup-numbers", &[
            json!({ "finstats_backup": FORMAT, "app_version": "2.3.1" }),
            json!({ "t": "playbacks", "r": { "id": 1, "source": "jellystat", "source_id": "jellystat:1", "user_id": "1:u1", "user_name": "alice", "item_id": "1:i1",
                "item_name": "Big Buck Bunny", "item_type": "Movie", "started_at": now - 7200, "ended_at": now - 6600, "duration_s": i64::MAX, "paused_s": -5,
                "position_s": i64::MAX, "runtime_s": i64::MIN, "start_position_s": i64::MAX, "pause_count": i64::MAX, "seek_count": -1, "deleted_at": i64::MAX } }),
        ]);
        restore(&target, &file, false, None).unwrap();
        let c = target.conn().unwrap();
        let got: (i64, i64, i64, i64, i64, i64, i64, i64) = c.query_row("SELECT duration_s, paused_s, position_s, runtime_s, start_position_s, pause_count, seek_count, deleted_at FROM playbacks", [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?))).unwrap();
        assert_eq!((got.0, got.1, got.2, got.3, got.4, got.5, got.6), (600, 0, PLACE_MAX_S, 0, PLACE_MAX_S, COUNT_MAX, 0));
        assert!(got.7 <= db::now(), "a deletion in years to come is never purged");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A season or episode number no show has is no number at all, as it is from Jellyfin or an import
    /// (`playback::bounded_index`): the pages that count from one episode to the next take them as they are stored.
    /// A season by year and an episode by date are real numbers and stay.
    #[test]
    fn a_restored_play_s_season_and_episode_are_numbers_a_show_can_have() {
        let now = db::now();
        let episode = |id: i64, season: Value, number: Value| json!({ "t": "playbacks", "r": { "id": id, "source": "jellystat", "source_id": format!("jellystat:{id}"),
            "user_id": "1:u1", "user_name": "alice", "item_id": format!("1:e{id}"), "item_name": "Pilot", "item_type": "Episode", "series_id": "1:s1", "series_name": "Low Orbit",
            "started_at": now - 7200 + id * 600, "ended_at": now - 6600 + id * 600, "duration_s": 600, "season_number": season, "episode_number": number } });
        let (tmp, target, file) = restoring("backup-episode-numbers", &[
            json!({ "finstats_backup": FORMAT, "app_version": "2.4.1" }),
            episode(1, json!(1), json!(0)),
            episode(2, json!(1), json!(i64::MAX)),
            episode(3, json!(i64::MIN), json!(-1)),
            episode(4, json!(2024), json!(20_240_315)),
            episode(5, json!("1"), json!(1.5)),
            episode(6, Value::Null, json!(i32::MAX)),
        ]);
        assert_eq!(restore(&target, &file, false, None).unwrap().plays_imported, 6);
        let c = target.conn().unwrap();
        let got: Vec<(Option<i64>, Option<i64>)> = c.prepare("SELECT season_number, episode_number FROM playbacks ORDER BY started_at").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        // An episode left without its number keeps the season it came with: the library has no numbers for it, and what
        // the library cannot give never replaces what a play has (`sync::backfill_playbacks`).
        assert_eq!(got, [(Some(1), Some(0)), (Some(1), None), (None, None), (Some(2024), Some(20_240_315)), (None, None), (None, Some(i32::MAX as i64))]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A file that unpacks to far more than its own size (blank lines counted) is refused before anything is written: a
    /// few megabytes of gzipped blank lines held the database's write lock for most of a minute.
    #[test]
    fn a_file_that_unpacks_to_far_more_than_it_is_refused_before_anything_is_written() {
        let (tmp, target, _) = restoring("backup-bomb", &[]);
        let file = tmp.join("bomb.jsonl.gz");
        let mut gz = GzEncoder::new(File::create(&file).unwrap(), Compression::new(9));
        writeln!(gz, "{}", json!({ "finstats_backup": FORMAT, "app_version": "2.3.1" })).unwrap();
        writeln!(gz, "{}", a_play()).unwrap();
        gz.write_all(&vec![b'\n'; 4 << 20]).unwrap();
        gz.finish().unwrap();
        let limits = Limits { ratio: 100, floor: 1 << 20, cap: 1 << 40 };
        let err = format!("{:#}", restore_within(&target, &file, false, None, limits).expect_err("a bomb was restored"));
        assert!(err.contains("unpacks to far more"), "{err}");
        assert_eq!(plays(&target), 0, "a refused file wrote a play");
        let capped = Limits { ratio: 1_000_000, floor: 0, cap: 1 << 20 };
        assert!(restore_within(&target, &file, false, None, capped).is_err(), "past the cap whatever the ratio");
        // Nothing is written from a file that is wrong further down either: it is all read before anything is written.
        let (tmp2, target2, bad) = restoring("backup-bad-end", &[json!({ "finstats_backup": FORMAT, "app_version": "2.3.1" }), a_play()]);
        std::fs::OpenOptions::new().append(true).open(&bad).unwrap().write_all(b"not json\n").unwrap();
        assert!(restore(&target2, &bad, false, None).is_err());
        assert_eq!(plays(&target2), 0);
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::remove_dir_all(&tmp2);
    }

    /// However many grant rows a backup holds, one entry is held per person, the narrowest of what they say, and no
    /// more people than any household has: every row was held, and applied in the restore's last transaction.
    #[test]
    fn grants_are_held_once_per_person_and_never_past_a_household() {
        let mut held = HashMap::new();
        let row = |user: &str, perms: &str| json!({ "user_id": user, "permissions": perms, "updated_at": 5 }).as_object().unwrap().clone();
        hold_grant(&mut held, &row("u1", r#"["see_everyone","manage"]"#));
        for _ in 0..1000 {
            hold_grant(&mut held, &row("u1", r#"["see_everyone","see_network"]"#));
        }
        assert_eq!(held.len(), 1);
        assert_eq!(held["u1"]["permissions"], json!(r#"["see_everyone"]"#), "the narrowest of what the rows say");
        for n in 0..GRANTS_HELD + 50 {
            hold_grant(&mut held, &row(&format!("p{n}"), "[]"));
        }
        assert_eq!(held.len(), GRANTS_HELD);
    }

    /// What is held of a grant row is the person, their grants and when: names FinStats grants, each once. A row's other
    /// columns, and a list of the same name repeated a million times, were held whole and compared name by name.
    #[test]
    fn a_held_grant_is_the_person_and_their_grants_each_once() {
        let mut held = HashMap::new();
        let long = serde_json::to_string(&vec!["see_everyone"; 100_000].into_iter().chain(["manage", "made_up"]).collect::<Vec<_>>()).unwrap();
        let row = json!({ "user_id": "u1", "permissions": long, "updated_at": 5, "padding": "x".repeat(1 << 20) }).as_object().unwrap().clone();
        hold_grant(&mut held, &row);
        hold_grant(&mut held, &row);
        let kept = &held["u1"];
        assert_eq!(kept.keys().map(String::as_str).collect::<Vec<_>>(), vec!["permissions", "updated_at", "user_id"]);
        let list: Vec<String> = serde_json::from_str(kept["permissions"].as_str().unwrap()).unwrap();
        assert_eq!(list, vec!["see_everyone".to_string(), "manage".to_string()], "names FinStats grants, each once");
    }

    /// An audit row is checked against what this install had before the restore, and against the restore's own rows by
    /// a hash, never against every row it wrote with the same time: a file of rows sharing one moment made each check
    /// longer than the last.
    #[test]
    fn an_audit_row_is_checked_for_doubles_without_reading_what_the_restore_wrote() {
        let c = db::Db::open_in_memory().unwrap().conn().unwrap();
        let plan: Vec<String> = c.prepare(&format!("EXPLAIN QUERY PLAN {AUDIT_DOUBLE}")).unwrap().query_map(params_from_iter(std::iter::repeat_n(SqlValue::Null, 7)), |r| r.get::<_, String>(3)).unwrap().map(Result::unwrap).collect();
        let plan = plan.join(" | ");
        assert!(plan.contains("idx_audit_double (at=? AND kind=? AND <expr>=? AND <expr>=? AND detail=? AND rowid<?)"), "{plan}");
        let (tmp, target, file) = restoring("backup-audit-doubles", &[
            json!({ "finstats_backup": FORMAT, "app_version": "2.3.1" }),
            json!({ "t": "audit", "r": { "id": 1, "at": 1_700_000_000i64, "kind": "sign_in", "user_id": "1:u1", "target": "a", "detail": "{}" } }),
            json!({ "t": "audit", "r": { "id": 2, "at": 1_700_000_000i64, "kind": "sign_in", "user_id": "1:u1", "target": "a", "detail": "{}" } }),
            json!({ "t": "audit", "r": { "id": 3, "at": 1_700_000_000i64, "kind": "sign_in", "user_id": "1:u1", "target": "b", "detail": "{}" } }),
        ]);
        restore(&target, &file, false, None).unwrap();
        restore(&target, &file, false, None).unwrap();
        let n: i64 = target.conn().unwrap().query_row("SELECT COUNT(*) FROM audit WHERE kind = 'sign_in'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2, "a double in the file, or the same file twice");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Looking for a double of one audit row reads about that row, however many this install already has at the same
    /// moment: restoring a file of rows sharing one moment a second time compared each with every one the first wrote.
    #[test]
    fn an_audit_double_is_looked_for_without_reading_every_row_of_its_moment() {
        use crate::db::rusqlite::StatementStatus;
        let c = db::Db::open_in_memory().unwrap().conn().unwrap();
        for n in 0..2000 {
            c.execute("INSERT INTO audit(at, kind, user_id, target, detail) VALUES (1700000000, 'sign_in', 'u1', 'a', ?1)", [format!("{{\"n\":{n}}}")]).unwrap();
        }
        let mut stmt = c.prepare(AUDIT_DOUBLE).unwrap();
        let args = [SqlValue::from(1_700_000_000i64), "sign_in".to_string().into(), "u1".to_string().into(), "a".to_string().into(), r#"{"n":1999}"#.to_string().into(), "{}".to_string().into(), SqlValue::from(i64::MAX)];
        let found: i64 = stmt.query_row(params_from_iter(args.iter()), |r| r.get(0)).unwrap();
        assert_eq!(found, 1);
        let steps = stmt.get_status(StatementStatus::VmStep);
        assert!(steps < 200, "{steps} steps for one row among 2000 at the same moment");
    }

    /// A row of the server log or a device from no time FinStats ran at is not restored: one dated in years to come froze
    /// the activity log's reads for good.
    #[test]
    fn server_log_rows_and_devices_from_no_real_time_are_not_restored() {
        let now = db::now();
        let (tmp, target, file) = restoring("backup-times", &[
            json!({ "finstats_backup": FORMAT, "app_version": "2.3.1" }),
            json!({ "t": "server_events", "r": { "id": 1, "date": now - 3600, "name": "a sign-in", "remote_ip": "" } }),
            json!({ "t": "server_events", "r": { "id": 2, "date": 4_102_444_800i64, "name": "from the future", "remote_ip": "" } }),
            json!({ "t": "server_events", "r": { "id": 3, "date": 0, "name": "from 1970", "remote_ip": "" } }),
            json!({ "t": "devices", "r": { "device_id": "tv", "user_id": "1:u1", "first_seen": now - 3600, "last_seen": now - 60 } }),
            json!({ "t": "devices", "r": { "device_id": "phone", "user_id": "1:u1", "first_seen": now - 3600, "last_seen": 4_102_444_800i64 } }),
        ]);
        restore(&target, &file, false, None).unwrap();
        let c = target.conn().unwrap();
        let ids: Vec<i64> = c.prepare("SELECT id FROM server_events").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        let devices: Vec<String> = c.prepare("SELECT device_id FROM devices").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!((ids, devices), (vec![1], vec!["tv".to_string()]));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_backup_from_a_newer_finstats_is_refused_and_nothing_is_restored() {
        let (tmp, target, file) = restoring("backup-newer", &[json!({ "finstats_backup": FORMAT + 1, "app_version": "99.0.0" }), a_play()]);
        let err = format!("{:#}", restore(&target, &file, true, None).expect_err("restored a format it does not know"));
        assert!(err.contains("newer FinStats") && err.contains("Update FinStats"), "{err}");
        assert_eq!(plays(&target), 0, "a refused backup wrote a play");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn an_empty_file_is_refused_as_empty_and_a_header_alone_restores_nothing() {
        for (what, lines) in [("nothing at all", vec![]), ("blank lines", vec![json!(null)])] {
            let (tmp, target, file) = restoring("backup-empty", &lines);
            if what == "blank lines" {
                std::fs::write(&file, "\n   \n\n").unwrap();
            }
            let err = format!("{:#}", restore(&target, &file, true, None).expect_err(what));
            assert!(err.contains("The file is empty"), "{what}: {err}");
            let _ = std::fs::remove_dir_all(&tmp);
        }
        let (tmp, target, file) = restoring("backup-header", &[json!({ "finstats_backup": FORMAT, "app_version": "2.2.0" })]);
        let r = restore(&target, &file, true, None).unwrap();
        assert_eq!((r.plays_imported, r.events, r.other_rows, r.settings_restored), (0, 0, 0, false));
        assert_eq!(r.from_version.as_deref(), Some("2.2.0"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Settings this version can read but would refuse to save are not restored either: a backup must not
    /// plant a value the settings page could never have stored.
    #[test]
    fn settings_this_version_refuses_are_not_restored() {
        let refused = serde_json::to_string(&Settings { min_play_s: 7, home_addresses: vec!["not an address".into()], ..Settings::default() }).unwrap();
        let (tmp, target, file) = restoring("backup-refused-settings", &[
            json!({ "finstats_backup": FORMAT, "app_version": "2.2.0" }),
            json!({ "t": "settings", "r": { "key": "settings", "value": refused } }),
            a_play(),
        ]);
        let r = restore(&target, &file, true, None).unwrap();
        assert!(!r.settings_restored);
        assert_eq!(r.plays_imported, 1, "the history did not come back with the settings refused");
        let now = Settings::load(&target.conn().unwrap()).unwrap();
        assert_eq!((now.min_play_s, now.home_addresses.len()), (42, 0), "the install's own settings were changed");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Files move between versions. One from a FinStats that keeps another settings row beside the settings must
    /// still bring the settings back, rather than reading whichever row came last as if it were them.
    #[test]
    fn only_the_settings_row_is_read_as_the_settings() {
        let (tmp, target, file) = restoring("backup-settings-key", &[
            json!({ "finstats_backup": FORMAT, "app_version": "2.9.0" }),
            json!({ "t": "settings", "r": { "key": "settings", "value": serde_json::to_string(&Settings { min_play_s: 7, ..Settings::default() }).unwrap() } }),
            json!({ "t": "settings", "r": { "key": "something_newer", "value": "{\"min_play_s\": 99}" } }),
        ]);
        let r = restore(&target, &file, true, None).unwrap();
        assert!(r.settings_restored, "the settings were not restored");
        assert_eq!(Settings::load(&target.conn().unwrap()).unwrap().min_play_s, 7, "another row was read as the settings");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_backup_from_before_seek_origins_were_kept_gets_them_back_on_restore() {
        // A file written by a version before migration 21 carries a seek's origin only in its label.
        // Restoring is the one other way such a row arrives, so the restore does what the migration did.
        let tmp = std::env::temp_dir().join(format!("finstats-seek-origin-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let source = Db::open(&tmp.join("source.db")).unwrap();
        source
            .conn()
            .unwrap()
            .execute_batch(
                "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
                   VALUES (7, 'live', '1:u1', 'alice', '1:i1', 'Big Buck Bunny', 'Movie', 1700001000, 1700001600, 600);
                 INSERT INTO playback_events(playback_id, at, kind, position_s, from_s, detail) VALUES
                   (7, 1000, 'start', 0, NULL, NULL), (7, 1100, 'seek', 900, NULL, '1:45 → 15:00'), (7, 1200, 'seek', 30, NULL, '16:40 → 0:30');",
            )
            .unwrap();
        let made = export(&source, &dir(&tmp), None).unwrap();
        let target = Db::open(&tmp.join("target.db")).unwrap();
        restore(&target, &dir(&tmp).join(&made.name), false, None).unwrap();
        let c = target.conn().unwrap();
        let from: Vec<Option<i64>> = c
            .prepare("SELECT from_s FROM playback_events ORDER BY at").unwrap()
            .query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        assert_eq!(from, [None, Some(105), Some(1000)]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_play_another_tracker_already_holds_is_not_restored_again_but_a_restart_still_is() {
        let tmp = std::env::temp_dir().join(format!("finstats-restore-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let source = Db::open(&tmp.join("source.db")).unwrap();
        source
            .conn()
            .unwrap()
            .execute_batch(
                "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, device_id)
                   VALUES ('live', '1:u1', 'alice', '1:i1', 'Big Buck Bunny', 'Movie', 1700100000, 1700100600, 600, 'tv'),
                          ('live', '1:u1', 'alice', '1:i1', 'Big Buck Bunny', 'Movie', 1700100180, 1700100900, 600, 'phone');",
            )
            .unwrap();
        let made = export(&source, &dir(&tmp), None).unwrap();
        let file = dir(&tmp).join(&made.name);

        // Both are real: alice started it on the television and again on her phone three minutes
        // later. A restore must keep both.
        let empty = Db::open(&tmp.join("empty.db")).unwrap();
        assert_eq!(restore(&empty, &file, false, None).unwrap().plays_imported, 2);

        // But an install that imported the same evening from Streamystats already has it.
        let imported = Db::open(&tmp.join("imported.db")).unwrap();
        imported
            .conn()
            .unwrap()
            .execute_batch(
                "INSERT INTO playbacks(source, source_id, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
                   VALUES ('streamystats', 'streamystats:1', '1:u1', 'alice', '1:i1', 'Big Buck Bunny', 'Movie', 1700100045, 1700100650, 600);",
            )
            .unwrap();
        let r = restore(&imported, &file, false, None).unwrap();
        assert_eq!((r.plays_imported, r.plays_skipped), (0, 2));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
