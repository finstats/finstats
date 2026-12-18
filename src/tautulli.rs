//! Import of Tautulli history: what Plex played, brought over to Jellyfin.
//!
//! A Tautulli backup is its own SQLite database (often zipped by the download). What it means, learned from a real one:
//! - **People are Plex's, not Jellyfin's.** Names do not line up, so nothing is guessed: the owner wires each Plex user
//!   to a Jellyfin user by hand (Settings → Import), several Plex users may go into one Jellyfin user, and a Plex user
//!   without a wire is not imported at all.
//! - **Titles are Plex's too**: every id is `plex://…` or `local://…`, with no TMDB, TVDB or IMDb id beside it. A play
//!   is written under a stand-in id (`plex:<rating key>`, and for a second title met under one key an id of its own,
//!   `relink::STAND_IN`: a library built again counts its keys from the start) with the names Jellyfin would give it, and `relink` attaches
//!   it the way it attaches a renamed title: a film by its title and year (written as `Title (2008)` so the year
//!   travels), an episode by its show and its season and episode number. One that is not on the server stays a play
//!   of that name, and is attached whenever the title arrives.
//! - **One viewing can be several rows**: a resumed play continues the row it resumed, and every row of it carries
//!   the first one's id in `reference_id`. Each viewing is one play here: from its first start to its last stop, the
//!   time it ran without the time it was paused (`paused_counter`), stopped where its last row left off.
//! - `view_offset` is where playback was when the row ended (milliseconds) and counts only beside the runtime
//!   (`duration`) it is a position in. `paused_counter` is seconds.
//! - **Music is not imported** (the owner's decision): a track's name alone does not say which track it is.
//! - `users` holds every Plex user's access tokens and e-mail address. They are never read: the board is built from
//!   ids, names and play counts only, and the uploaded file is removed after the import, on cancel and at start-up.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::db::rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use crate::db::{Db, rusqlite};
use crate::media::Streams;
use crate::playback::PlayRecord;
use crate::state::Tasks;

pub const TASK: &str = "import_tautulli";

/// What a play from Tautulli says it came from.
pub const SOURCE: &str = "tautulli";

/// Where an uploaded backup waits for its wires, in the data folder.
pub const UPLOAD: &str = "tautulli-upload.db";

/// A Plex user as the board shows them.
#[derive(Debug, Serialize, PartialEq)]
pub struct PlexUser {
    pub id: i64,
    pub name: String,
    /// Viewings that would be imported: films and episodes.
    pub plays: i64,
    pub first_at: Option<i64>,
    pub last_at: Option<i64>,
}

/// One wire: a Plex user into a Jellyfin user.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Wire {
    pub plex_user_id: i64,
    pub jellyfin_user_id: String,
}

#[derive(Debug, Default, Serialize, Clone, PartialEq)]
pub struct ImportResult {
    pub plays_imported: u64,
    pub plays_skipped: u64,
    /// Viewings of Plex users who got no wire.
    pub not_wired: u64,
    /// Viewings of anything but a film or an episode (music, clips, photos, Live TV), which are not imported.
    pub other_media: u64,
    pub users_wired: u64,
    /// Viewings from no time a server ran.
    pub unreadable_rows: u64,
    /// Viewings already here that were resumed since: the time since was added to them.
    pub plays_extended: u64,
    /// Viewings of this backup that somebody else has too, from an import with another wire ([`misplaced`]).
    pub misplaced: u64,
}

/// The setting that names the last import's viewings that somebody else has too: the ids of those plays, as a JSON array.
const MISPLACED_KEY: &str = "tautulli_misplaced";

/// Those of them that are still somebody's, as a condition on `?1`, which is the stored array.
const MISPLACED_SQL: &str = "id IN (SELECT value FROM json_each(?1)) AND source = 'tautulli' AND active = 0 AND deleted_at IS NULL";

fn misplaced_ids(conn: &Connection) -> Result<String> {
    Ok(crate::db::get_setting(conn, MISPLACED_KEY)?.unwrap_or_else(|| "[]".into()))
}

/// How many of the last import's viewings somebody else has too, and nobody has said yet what should become of those. One
/// Plex user's viewing is one person's: the other got it from an import with the wrong wire.
pub fn misplaced(conn: &Connection) -> Result<usize> {
    Ok(conn.query_row(&format!("SELECT COUNT(*) FROM visible_playbacks WHERE {MISPLACED_SQL}"), [misplaced_ids(conn)?], |r| r.get::<_, i64>(0))? as usize)
}

/// The owner's word on them: into the trash, where they can be brought back from for thirty days, or left as they are. How
/// many were moved. Not asked again until the next import finds some.
pub fn settle_misplaced(conn: &mut Connection, to_trash: bool, now: i64, group_window_s: i64) -> Result<usize> {
    let tx = conn.transaction()?;
    let moved = match to_trash {
        true => tx.execute(&format!("UPDATE playbacks SET deleted_at = ?2, group_id = NULL WHERE {MISPLACED_SQL}"), params![misplaced_ids(&tx)?, now])?,
        false => 0,
    };
    tx.execute("DELETE FROM settings WHERE key = ?1", [MISPLACED_KEY])?;
    tx.commit()?;
    if moved > 0 {
        crate::db::after_commit("the move of misplaced viewings to the trash", crate::groups::detect(conn, group_window_s, None));
    }
    Ok(moved)
}

/// The plays this viewing was written as for anybody but `user`: its own row id, begun the same second.
fn elsewhere(conn: &Connection, row_id: &str, user: &str, started_at: i64) -> Result<Vec<i64>> {
    Ok(conn
        .prepare_cached(
            "SELECT id FROM playbacks WHERE (source_id = ?1 OR (source_id > ?1 || ':' AND source_id < ?1 || ';')) AND user_id <> ?2 AND started_at = ?3
               AND source = 'tautulli' AND deleted_at IS NULL",
        )?
        .query_map(params![row_id, user, started_at], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
}

/// Adds to a viewing already here what Tautulli has seen of it since: resumed, it ends later. Its own row alone, and never
/// where another tracker (FinStats, by then) has that person playing the title in the time added, which would count twice.
fn extend(conn: &Connection, rec: &PlayRecord) -> Result<bool> {
    Ok(conn
        .prepare_cached(
            "UPDATE playbacks SET ended_at = ?2, duration_s = MAX(duration_s, ?3), paused_s = MAX(paused_s, ?4), position_s = COALESCE(?5, position_s)
             WHERE source_id = ?1 AND source = 'tautulli' AND user_id = ?6 AND started_at = ?7 AND ended_at < ?2 AND active = 0 AND deleted_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM playbacks o WHERE o.user_id = playbacks.user_id AND o.item_id = playbacks.item_id AND o.id <> playbacks.id
                                 AND o.deleted_at IS NULL AND o.started_at < ?2 AND o.ended_at > playbacks.ended_at)",
        )?
        .execute(params![rec.source_id, rec.ended_at, rec.duration_s, rec.paused_s, rec.position_s, rec.user_id, rec.started_at])?
        > 0)
}

/// If the upload is a zip (Tautulli's download is), put the one database inside in its place. A file that is not a
/// zip is left as it is, for `open` to judge.
pub fn unpack(path: &Path) -> Result<()> {
    let mut file = std::fs::File::open(path).context("opening the uploaded backup")?;
    let mut magic = [0u8; 4];
    if file.read(&mut magic)? < 4 || magic != *b"PK\x03\x04" {
        return Ok(());
    }
    let entry = zip_entry(&mut file)?;
    file.seek(SeekFrom::Start(entry.local_at))?;
    let mut header = [0u8; 30];
    file.read_exact(&mut header)?;
    let skip = u16_at(&header, 26) as u64 + u16_at(&header, 28) as u64;
    file.seek(SeekFrom::Current(skip as i64))?;
    let packed = (&mut file).take(entry.packed);
    let unpacked = path.with_extension("unpacking");
    let written = {
        // Every Plex user's tokens: for the user FinStats runs as alone.
        let _ = std::fs::remove_file(&unpacked);
        let mut out = crate::db::private_new_file().open(&unpacked).context("unpacking the backup")?;
        match inflate(entry.method, packed, entry.size, &mut out) {
            Some(written) => written,
            None => {
                let _ = std::fs::remove_file(&unpacked);
                bail!(crate::i18n::t("server.tautulli.zip_method", &[("method", entry.method.to_string().into())]));
            }
        }
    };
    match written {
        Ok(n) if n == entry.size => Ok(std::fs::rename(&unpacked, path)?),
        Ok(_) | Err(_) => {
            let _ = std::fs::remove_file(&unpacked);
            bail!(crate::i18n::t("server.tautulli.zip_damaged", &[]))
        }
    }
}

/// One entry written out, never past the size its directory claims (and one byte more, to see that it lied): a few
/// megabytes of deflated zeros inflate into everything the disk has. `None` for a method that is not read.
fn inflate(method: u16, packed: impl Read, size: u64, out: &mut impl std::io::Write) -> Option<std::io::Result<u64>> {
    match method {
        0 => Some(std::io::copy(&mut packed.take(size + 1), out)),
        8 => Some(std::io::copy(&mut flate2::read::DeflateDecoder::new(packed).take(size + 1), out)),
        _ => None,
    }
}

/// The one database in a zip, from its central directory.
struct ZipEntry {
    local_at: u64,
    packed: u64,
    size: u64,
    method: u16,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn zip_entry(file: &mut std::fs::File) -> Result<ZipEntry> {
    let len = file.metadata()?.len();
    // The directory's end record is at most 64 KiB of comment from the end of the file.
    let tail_len = len.min(22 + 65_535);
    file.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = vec![0u8; tail_len as usize];
    file.read_exact(&mut tail)?;
    let Some(end) = (0..tail.len().saturating_sub(21)).rev().find(|&i| u32_at(&tail, i) == 0x0605_4b50) else {
        bail!(crate::i18n::t("server.tautulli.zip_damaged", &[]));
    };
    let (count, dir_len, dir_at) = (u16_at(&tail, end + 10), u32_at(&tail, end + 12), u32_at(&tail, end + 16));
    // A directory that says it is larger than the file is not read into memory at its word.
    if dir_at as u64 + dir_len as u64 > len {
        bail!(crate::i18n::t("server.tautulli.zip_damaged", &[]));
    }
    file.seek(SeekFrom::Start(dir_at as u64))?;
    let mut dir = vec![0u8; dir_len as usize];
    file.read_exact(&mut dir).context("reading the zip")?;
    let (mut at, mut found) = (0usize, vec![]);
    for _ in 0..count {
        if at + 46 > dir.len() || u32_at(&dir, at) != 0x0201_4b50 {
            bail!(crate::i18n::t("server.tautulli.zip_damaged", &[]));
        }
        let name_len = u16_at(&dir, at + 28) as usize;
        let Some(name) = dir.get(at + 46..at + 46 + name_len).map(|n| String::from_utf8_lossy(n).to_string()) else {
            bail!(crate::i18n::t("server.tautulli.zip_damaged", &[]));
        };
        let base = name.rsplit('/').next().unwrap_or_default();
        if name.to_lowercase().ends_with(".db") && !name.starts_with("__MACOSX") && !base.starts_with("._") {
            found.push(ZipEntry { method: u16_at(&dir, at + 10), packed: u32_at(&dir, at + 20) as u64, size: u32_at(&dir, at + 24) as u64, local_at: u32_at(&dir, at + 42) as u64 });
        }
        at += 46 + name_len + u16_at(&dir, at + 30) as usize + u16_at(&dir, at + 32) as usize;
    }
    match found.len() {
        1 => Ok(found.pop().expect("one")),
        0 => bail!(crate::i18n::t("server.tautulli.zip_without_database", &[])),
        _ => bail!(crate::i18n::t("server.tautulli.zip_with_databases", &[])),
    }
}

/// Remove an uploaded backup (and what an interrupted upload or unpacking left) once it is older than `older_than`:
/// it holds every Plex user's access tokens, so it is kept only while it waits for its wires. `true` when anything went.
pub fn sweep(data_dir: &Path, older_than: std::time::Duration) -> bool {
    let stem = format!("{}.", UPLOAD.trim_end_matches(".db"));
    // Each upload arrives in a part of its own (`tautulli-upload.<n>.part`) and is unpacked beside it; the viewings an import
    // keeps aside while it reads are beside it too (`import::Spool`).
    // An older version read it with a journal beside it, which SQLite then left behind: `-wal` and `-shm`.
    let left = |name: &str| {
        let name = name.strip_suffix("-wal").or_else(|| name.strip_suffix("-shm")).unwrap_or(name);
        name == UPLOAD || (name.starts_with(&stem) && [".part", ".unpacking", ".rows"].iter().any(|end| name.ends_with(end)))
    };
    let names: Vec<String> = std::fs::read_dir(data_dir).map(|d| d.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| left(n)).collect()).unwrap_or_default();
    let mut swept = false;
    for name in names {
        let path = data_dir.join(name);
        let old = std::fs::metadata(&path).and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().unwrap_or_default() >= older_than);
        if old && std::fs::remove_file(&path).is_ok() {
            swept = true;
        }
    }
    swept
}

/// `file:<path>?immutable=1`, the path's bytes escaped as a URI needs them. `None` for a path that is not absolute and
/// cannot be made so.
fn immutable_uri(path: &Path) -> Option<String> {
    let path = std::path::absolute(path).ok()?;
    let mut out = String::from("file:");
    for b in path.to_str()?.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out.push_str("?immutable=1");
    Some(out)
}

/// Every table the import reads from a backup.
const READ: [&str; 4] = ["session_history", "session_history_metadata", "session_history_media_info", "users"];

/// The backup, read-only, once it is plainly a Tautulli database.
///
/// It is somebody else's file. It is read before the import takes FinStats' write lock (`run`), but the import keeps the
/// one slot a history writer has, and FinStats cannot stop, for as long as the reading takes. So SQLite reads it
/// defensively and trusts nothing its schema says, and every name the import reads must be a plain table: a view could be a recursive
/// query that never ends, a virtual table runs code of its own, and a generated column an expression on every row.
///
/// Whatever is read through it must be done within [`READ_WITHIN`] of its opening.
pub fn open(path: &Path) -> Result<Backup> {
    open_within(path, READ_WITHIN)
}

/// How long one reading of a backup may take. The largest real one is read in seconds, and while one is read no other
/// import or restore can start and FinStats cannot stop.
const READ_WITHIN: std::time::Duration = std::time::Duration::from_secs(600);

/// An open backup. Past its time, whatever SQLite is doing with it, and all it is asked afterwards, ends in an error.
#[derive(Debug)]
pub struct Backup {
    db: Connection,
    /// Dropped with the backup, which ends the thread that keeps the time.
    _open: std::sync::mpsc::Sender<()>,
}

impl std::ops::Deref for Backup {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.db
    }
}

/// Stop everything asked of `db` from `limit` on, until what this answers is dropped.
fn stop_after(db: &Connection, limit: std::time::Duration) -> std::sync::mpsc::Sender<()> {
    use std::sync::mpsc::RecvTimeoutError::Timeout;
    let (open, closed) = std::sync::mpsc::channel();
    let stop = db.get_interrupt_handle();
    std::thread::spawn(move || {
        let mut wait = limit;
        while closed.recv_timeout(wait) == Err(Timeout) {
            // An interrupt ends only what is running now, so it is said again for whatever is asked next.
            stop.interrupt();
            wait = std::time::Duration::from_millis(20);
        }
    });
    open
}

fn open_within(path: &Path, limit: std::time::Duration) -> Result<Backup> {
    let not_one = || anyhow::anyhow!(crate::i18n::t("server.tautulli.not_tautulli", &[]));
    // Immutable: nothing changes the file while it is read, so SQLite needs no journal, and a backup written in WAL mode
    // no longer leaves its `-wal` and `-shm` beside it for good.
    let t = Connection::open_with_flags(immutable_uri(path).ok_or_else(not_one)?, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI)
        .map_err(|_| not_one())?;
    let open = stop_after(&t, limit);
    t.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true).map_err(|_| not_one())?;
    t.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false).map_err(|_| not_one())?;
    t.execute_batch("PRAGMA cell_size_check = ON;").map_err(|_| not_one())?;
    let named: Vec<(String, bool)> = t
        .prepare(&format!(
            "SELECT name, type = 'table' AND sql LIKE 'CREATE TABLE%' FROM sqlite_master WHERE name IN ({})",
            READ.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(", ")
        ))
        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .map_err(|_| not_one())?;
    let plain = |n: &str| named.iter().any(|(name, plain)| name == n && *plain);
    // The media info is read where the backup has it; whatever has that name must be a table.
    if named.iter().any(|(_, plain)| !plain) || !["session_history", "session_history_metadata", "users"].iter().all(|n| plain(n)) {
        return Err(not_one());
    }
    // Nor may such a table compute anything as it is read: a generated column runs its expression on every row.
    for (name, _) in &named {
        let hidden: i64 = t.query_row("SELECT COUNT(*) FROM pragma_table_xinfo(?1) WHERE hidden <> 0", [name], |r| r.get(0)).map_err(|_| not_one())?;
        if hidden > 0 {
            return Err(not_one());
        }
    }
    // The import joins these on `id`, which Tautulli keeps unique: repeated, the join is the product of the copies. And as
    // integers: of any other kind in one table, no index fits the join, and every row of one is compared with all of another.
    for name in READ.iter().filter(|n| n.starts_with("session_history") && plain(n)) {
        let kind: Option<String> = t.query_row("SELECT type FROM pragma_table_xinfo(?1) WHERE name = 'id' COLLATE NOCASE", [name], |r| r.get(0)).optional().map_err(|_| not_one())?;
        if !kind.is_some_and(|k| k.to_ascii_uppercase().contains("INT")) {
            return Err(not_one());
        }
        let repeats: bool = t
            .query_row(&format!("SELECT EXISTS (SELECT 1 FROM {name} WHERE id IS NOT NULL GROUP BY id HAVING COUNT(*) > 1)"), [], |r| r.get(0))
            .map_err(|_| not_one())?;
        if repeats {
            return Err(not_one());
        }
    }
    Ok(Backup { db: t, _open: open })
}

/// The most of any text in the backup that is read: longer than any title, name or address, and a bound on what one row
/// of somebody else's file can make the import hold.
const TEXT_MAX: usize = 1000;

/// The most people a backup may name: every one of them is on the board, and no Plex server has a tenth as many.
const PEOPLE_MAX: i64 = 10_000;

/// What the board needs, and nothing else from `users`: never a token, never an address.
/// The history is read for everybody at once, never once per person: the file is somebody else's, with no index to help.
/// A person's viewings are counted as `read_viewings` makes them: one for each title of a reference, and no Live TV, which
/// an old backup does not say.
fn plex_users_sql(t: &Connection) -> Result<String> {
    let says_live = t.prepare("SELECT 1 FROM pragma_table_info('session_history_metadata') WHERE name = 'live'")?.exists([])?;
    let (metadata, not_live) = if says_live {
        ("LEFT JOIN session_history_metadata m ON m.id = h.id", "HAVING COALESCE(MAX(CAST(m.live AS INTEGER) <> 0), 0) = 0")
    } else {
        ("", "")
    };
    Ok(format!("WITH h AS MATERIALIZED (
        SELECT user_id, MAX(user) AS user, MIN(started) AS first_at, MAX(stopped) AS last_at
        FROM session_history WHERE user_id IS NOT NULL GROUP BY user_id),
    v AS MATERIALIZED (
        SELECT user_id, COUNT(*) AS plays FROM (
            SELECT h.user_id AS user_id FROM session_history h {metadata}
            WHERE h.user_id IS NOT NULL AND {SESSION_ROWS} AND {FILM_OR_EPISODE}
            GROUP BY h.user_id, h.reference_id, h.media_type, h.rating_key {not_live}) GROUP BY user_id),
    people AS (SELECT user_id FROM users WHERE user_id IS NOT NULL UNION SELECT user_id FROM h)
    SELECT CAST(p.user_id AS INTEGER),
           substr(COALESCE(NULLIF(TRIM(u.friendly_name), ''), NULLIF(TRIM(u.username), ''), h.user, 'Plex user ' || p.user_id), 1, 1000) AS name,
           COALESCE(v.plays, 0), h.first_at, h.last_at
    FROM people p LEFT JOIN users u ON u.user_id = p.user_id LEFT JOIN h ON h.user_id = p.user_id LEFT JOIN v ON v.user_id = p.user_id
    ORDER BY name COLLATE NOCASE, p.user_id"))
}

/// Every Plex user the backup knows, with how many viewings of theirs would come in. Never a token or an address.
/// A row is read as leniently as a session (`num`): one with no user id is left off, and a name that is not text is the
/// name the board gives anybody without one.
pub fn plex_users(t: &Connection) -> Result<Vec<PlexUser>> {
    use rusqlite::types::ValueRef;
    // Counted no further than the bound, before anything is read of them.
    for people in ["SELECT 1 FROM users", "SELECT DISTINCT user_id FROM session_history"] {
        let n: i64 = t.query_row(&format!("SELECT COUNT(*) FROM ({people} LIMIT ?1)"), [PEOPLE_MAX + 1], |r| r.get(0))?;
        if n > PEOPLE_MAX {
            bail!(crate::i18n::t("server.tautulli.not_tautulli", &[]));
        }
    }
    let rows: Vec<Option<PlexUser>> = t
        .prepare(&plex_users_sql(t)?)?
        .query_map([], |r| {
            let Some(id) = num(r, 0)? else { return Ok(None) };
            let name = match r.get_ref(1)? {
                ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
                _ => format!("Plex user {id}"),
            };
            Ok(Some(PlexUser { id, name, plays: num(r, 2)?.unwrap_or(0), first_at: num(r, 3)?, last_at: num(r, 4)? }))
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows.into_iter().flatten().collect())
}

/// The wires as a map from Plex user to Jellyfin user, or what is wrong with them.
pub fn check_wires(wires: &[Wire], plex: &HashSet<i64>, jellyfin: &HashSet<String>) -> Result<HashMap<i64, String>, String> {
    if wires.is_empty() {
        return Err(crate::i18n::t("server.tautulli.no_wires", &[]));
    }
    let mut map = HashMap::new();
    for w in wires {
        if !plex.contains(&w.plex_user_id) {
            return Err(crate::i18n::t("server.tautulli.no_such_plex_user", &[("id", w.plex_user_id.to_string().into())]));
        }
        // As the page was given it, or as a script from before ids carried a server would write it.
        let user = crate::ids::asked(&w.jellyfin_user_id);
        if !jellyfin.contains(&user) {
            return Err(crate::i18n::t("server.tautulli.no_such_jellyfin_user", &[]));
        }
        if map.insert(w.plex_user_id, user).is_some() {
            return Err(crate::i18n::t("server.tautulli.wired_twice", &[]));
        }
    }
    Ok(map)
}

/// The board: every Plex user in the backup, and every Jellyfin user they can be wired to.
pub fn board(db: &Db, path: &Path) -> Result<Value> {
    let plex = plex_users(&*open(path)?)?;
    let jellyfin: Vec<Value> = db
        .conn()?
        .prepare("SELECT id, name, image_tag IS NOT NULL FROM users WHERE removed = 0 ORDER BY name COLLATE NOCASE, id")?
        .query_map([], |r| Ok(json!({ "id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "has_image": r.get::<_, bool>(2)? })))?
        .collect::<Result<_, _>>()?;
    Ok(json!({ "plex_users": plex, "jellyfin_users": jellyfin }))
}

/// Plex user → Jellyfin user, and every Jellyfin user's name.
type Wired = (HashMap<i64, String>, HashMap<String, String>);

/// The wires checked against who is really there (the backup's Plex users and this server's Jellyfin users), with the
/// Jellyfin names the plays will carry; or, as the inner error, what is wrong with them.
fn wired(conn: &Connection, t: &Connection, wires: &[Wire]) -> Result<Result<Wired, String>> {
    let plex: HashSet<i64> = plex_users(t)?.into_iter().map(|u| u.id).collect();
    let names: HashMap<String, String> =
        conn.prepare("SELECT id, name FROM users WHERE removed = 0")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(check_wires(wires, &plex, &names.keys().cloned().collect()).map(|map| (map, names)))
}

/// Whether these wires can be imported from the backup at `path`, before anything starts: the inner error says why not.
pub fn check(db: &Db, path: &Path, wires: &[Wire]) -> Result<Result<(), String>> {
    // The backup is opened first: its checks read somebody else's file, and no connection of the pool waits on that.
    let t = open(path)?;
    Ok(wired(&*db.conn()?, &t, wires)?.map(|_| ()))
}

/// One row of `session_history`, with its metadata and its media info.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Session {
    id: i64,
    reference_id: i64,
    started: i64,
    stopped: i64,
    paused: i64,
    user_id: i64,
    media_type: String,
    rating_key: Option<i64>,
    show_key: Option<i64>,
    view_offset_ms: Option<i64>,
    ip: Option<String>,
    player: Option<String>,
    product: Option<String>,
    product_version: Option<String>,
    machine_id: Option<String>,
    title: Option<String>,
    show: Option<String>,
    season: Option<i64>,
    episode: Option<i64>,
    year: Option<i64>,
    duration_ms: Option<i64>,
    live: bool,
    decision: Option<String>,
    container: Option<String>,
    streams: Streams,
    transcode: Transcode,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Transcode {
    container: Option<String>,
    video_codec: Option<String>,
    audio_codec: Option<String>,
    audio_channels: Option<i64>,
    width: Option<i64>,
    height: Option<i64>,
    hw: Option<String>,
    video_decision: Option<String>,
    audio_decision: Option<String>,
    bitrate: Option<i64>,
}

/// The columns read, each with the name it is read by ([`session_of`]): where one stands in the row is worked out from
/// this one list, so a column added anywhere in it moves no other. Tautulli has added columns over the years, so
/// anything but the few every version has is read only where the backup has it, and is empty otherwise.
macro_rules! columns {
    ($($name:ident = ($alias:literal, $column:literal)),* $(,)?) => {
        #[derive(Clone, Copy)]
        enum Col {
            $($name),*
        }
        const COLUMNS: &[(&str, &str)] = &[$(($alias, $column)),*];
    };
}

columns! {
    Id = ("h", "id"), ReferenceId = ("h", "reference_id"), Started = ("h", "started"), Stopped = ("h", "stopped"), PausedCounter = ("h", "paused_counter"),
    UserId = ("h", "user_id"), MediaType = ("h", "media_type"), RatingKey = ("h", "rating_key"), GrandparentRatingKey = ("h", "grandparent_rating_key"),
    ViewOffset = ("h", "view_offset"), IpAddress = ("h", "ip_address"), Player = ("h", "player"), Product = ("h", "product"),
    ProductVersion = ("h", "product_version"), MachineId = ("h", "machine_id"),
    Title = ("m", "title"), GrandparentTitle = ("m", "grandparent_title"), ParentMediaIndex = ("m", "parent_media_index"), MediaIndex = ("m", "media_index"),
    Year = ("m", "year"), Duration = ("m", "duration"), Live = ("m", "live"),
    TranscodeDecision = ("i", "transcode_decision"), Container = ("i", "container"), Bitrate = ("i", "bitrate"), VideoCodec = ("i", "video_codec"),
    Width = ("i", "width"), Height = ("i", "height"), VideoDynamicRange = ("i", "video_dynamic_range"), VideoBitDepth = ("i", "video_bit_depth"),
    AudioCodec = ("i", "audio_codec"), AudioChannels = ("i", "audio_channels"), AudioLanguageCode = ("i", "audio_language_code"),
    SubtitleCodec = ("i", "subtitle_codec"), SubtitleLanguage = ("i", "subtitle_language"),
    TranscodeContainer = ("i", "transcode_container"), TranscodeVideoCodec = ("i", "transcode_video_codec"), TranscodeAudioCodec = ("i", "transcode_audio_codec"),
    TranscodeAudioChannels = ("i", "transcode_audio_channels"), TranscodeWidth = ("i", "transcode_width"), TranscodeHeight = ("i", "transcode_height"),
    TranscodeHwEncodeTitle = ("i", "transcode_hw_encode_title"), StreamVideoDecision = ("i", "stream_video_decision"),
    StreamAudioDecision = ("i", "stream_audio_decision"), StreamBitrate = ("i", "stream_bitrate"),
}

fn sessions_sql(t: &Connection) -> Result<String> {
    let table = |alias: &str| match alias {
        "h" => "session_history",
        "m" => "session_history_metadata",
        _ => "session_history_media_info",
    };
    let mut have: HashSet<(String, String)> = HashSet::new();
    for alias in ["h", "m", "i"] {
        let cols: Vec<String> = t.prepare(&format!("SELECT name FROM pragma_table_info('{}')", table(alias)))?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        have.extend(cols.into_iter().map(|c| (alias.to_string(), c)));
    }
    // Only names of our own reach the statement, and a value is read only as far as anything here could use it.
    let column = |a: &str, c: &str| {
        if have.contains(&(a.to_string(), c.to_string())) {
            format!("CASE typeof({a}.{c}) WHEN 'text' THEN substr({a}.{c}, 1, {TEXT_MAX}) WHEN 'blob' THEN NULL ELSE {a}.{c} END")
        } else {
            "NULL".into()
        }
    };
    let picked: Vec<String> = COLUMNS.iter().map(|(a, c)| column(a, c)).collect();
    let info = if have.iter().any(|(a, _)| a == "i") { "LEFT JOIN session_history_media_info i ON i.id = h.id" } else { "LEFT JOIN (SELECT NULL AS id) i ON 0" };
    Ok(format!(
        "SELECT {} FROM session_history h LEFT JOIN session_history_metadata m ON m.id = h.id {info}
         WHERE {SESSION_ROWS} AND {WIRED} AND {FILM_OR_EPISODE}
         ORDER BY h.reference_id, h.media_type, h.rating_key, h.started, h.id",
        picked.join(", ")
    ))
}

/// The rows of `session_history` that are a viewing at all.
const SESSION_ROWS: &str = "h.reference_id IS NOT NULL AND h.started IS NOT NULL AND h.stopped IS NOT NULL";
/// A row of somebody wired, given the wired Plex user ids as a JSON array in `?1`. The user id is read as `num` reads it.
const WIRED: &str = "(typeof(h.user_id) IN ('integer', 'real', 'text') AND CAST(h.user_id AS INTEGER) IN (SELECT value FROM json_each(?1)))";
/// A row of a film or an episode, the only media an import takes.
const FILM_OR_EPISODE: &str = "TRIM(COALESCE(h.media_type, '')) IN ('movie', 'episode')";

/// How many viewings the import leaves out without reading them: (of people nobody wired, of wired people's other media).
fn left_out(t: &Connection, wired_ids: &str) -> Result<(u64, u64)> {
    Ok(t.query_row(
        &format!(
            "SELECT COALESCE(SUM(NOT w), 0), COALESCE(SUM(w AND NOT film), 0) FROM (
                SELECT {WIRED} AS w, {FILM_OR_EPISODE} AS film FROM session_history h WHERE {SESSION_ROWS}
                GROUP BY h.reference_id, h.media_type, h.rating_key)"
        ),
        [wired_ids],
        |r| Ok((r.get::<_, i64>(0)?.max(0) as u64, r.get::<_, i64>(1)?.max(0) as u64)),
    )?)
}

/// A number as Tautulli keeps it: an integer, or text (an empty string where it has none, and some numbers written
/// out), and nothing else. A strict read failed the whole import on the first film without a show number.
fn num(r: &rusqlite::Row, i: usize) -> rusqlite::Result<Option<i64>> {
    use rusqlite::types::ValueRef;
    Ok(match r.get_ref(i)? {
        ValueRef::Integer(n) => Some(n),
        ValueRef::Real(f) => Some(f as i64),
        ValueRef::Text(t) => std::str::from_utf8(t).ok().map(str::trim).and_then(|t| t.parse::<i64>().ok().or_else(|| t.parse::<f64>().ok().map(|f| f as i64))),
        ValueRef::Null | ValueRef::Blob(_) => None,
    })
}

fn session_of(r: &rusqlite::Row) -> rusqlite::Result<Session> {
    use rusqlite::types::ValueRef;
    let num = |c: Col| num(r, c as usize);
    // Text as leniently as numbers: a version or a container written as a number is still what it says.
    let text = |c: Col| -> rusqlite::Result<Option<String>> {
        Ok(match r.get_ref(c as usize)? {
            ValueRef::Text(t) => Some(String::from_utf8_lossy(t).trim().to_string()),
            ValueRef::Integer(n) => Some(n.to_string()),
            ValueRef::Real(f) => Some(f.to_string()),
            ValueRef::Null | ValueRef::Blob(_) => None,
        }
        .filter(|s| !s.is_empty()))
    };
    Ok(Session {
        id: num(Col::Id)?.unwrap_or_default(),
        reference_id: num(Col::ReferenceId)?.unwrap_or_default(),
        started: num(Col::Started)?.unwrap_or_default(),
        stopped: num(Col::Stopped)?.unwrap_or_default(),
        paused: num(Col::PausedCounter)?.unwrap_or(0).max(0),
        user_id: num(Col::UserId)?.unwrap_or(-1),
        media_type: text(Col::MediaType)?.unwrap_or_default(),
        rating_key: num(Col::RatingKey)?,
        show_key: num(Col::GrandparentRatingKey)?,
        view_offset_ms: num(Col::ViewOffset)?,
        ip: text(Col::IpAddress)?,
        player: text(Col::Player)?,
        product: text(Col::Product)?,
        product_version: text(Col::ProductVersion)?,
        machine_id: text(Col::MachineId)?,
        title: text(Col::Title)?,
        show: text(Col::GrandparentTitle)?,
        season: crate::playback::bounded_index(num(Col::ParentMediaIndex)?),
        episode: crate::playback::bounded_index(num(Col::MediaIndex)?),
        year: num(Col::Year)?,
        duration_ms: num(Col::Duration)?,
        live: num(Col::Live)?.unwrap_or(0) != 0,
        decision: text(Col::TranscodeDecision)?,
        container: text(Col::Container)?,
        streams: Streams {
            bitrate: num(Col::Bitrate)?.and_then(|kbps| kbps.checked_mul(1000)),
            video_codec: text(Col::VideoCodec)?,
            width: num(Col::Width)?,
            height: num(Col::Height)?,
            video_range: text(Col::VideoDynamicRange)?,
            bit_depth: num(Col::VideoBitDepth)?,
            audio_codec: text(Col::AudioCodec)?,
            audio_channels: num(Col::AudioChannels)?,
            audio_language: text(Col::AudioLanguageCode)?,
            subtitle_codec: text(Col::SubtitleCodec)?,
            subtitle_language: text(Col::SubtitleLanguage)?,
        },
        transcode: Transcode {
            container: text(Col::TranscodeContainer)?,
            video_codec: text(Col::TranscodeVideoCodec)?,
            audio_codec: text(Col::TranscodeAudioCodec)?,
            audio_channels: num(Col::TranscodeAudioChannels)?,
            width: num(Col::TranscodeWidth)?,
            height: num(Col::TranscodeHeight)?,
            hw: text(Col::TranscodeHwEncodeTitle)?,
            video_decision: text(Col::StreamVideoDecision)?,
            audio_decision: text(Col::StreamAudioDecision)?,
            bitrate: num(Col::StreamBitrate)?.and_then(|kbps| kbps.checked_mul(1000)),
        },
    })
}

/// How Plex served it, as Jellyfin would have said it, and through the same remux rule as a live play.
fn served(s: &Session) -> (String, Option<Value>) {
    let reported = match s.decision.as_deref() {
        Some("transcode") => "Transcode",
        Some("copy") => "DirectStream",
        _ => "DirectPlay",
    };
    if reported == "DirectPlay" {
        return (reported.into(), None);
    }
    let direct = |d: &Option<String>| matches!(d.as_deref(), Some("copy" | "direct play"));
    let t = &s.transcode;
    let transcode = json!({
        "video_codec": t.video_codec, "audio_codec": t.audio_codec, "container": t.container,
        "is_video_direct": direct(&t.video_decision), "is_audio_direct": direct(&t.audio_decision),
        "hw_accel": t.hw, "reasons": [], "bitrate": t.bitrate, "width": t.width, "height": t.height, "audio_channels": t.audio_channels,
    });
    (crate::media::effective_play_method(Some(reported), Some(&transcode)), Some(transcode))
}

/// The ids a viewing's play is written under, its own and its show's: the key Plex knew each by, or an id of its own for
/// a title whose key another title had first ([`crate::relink::stand_in_id`]).
///
/// `choices` is every key the owner located before a choice said which title it was for ([`untitled_choices`]), with the
/// first title the backup has under it once one was seen: the choice is that title's, so any other gets its own id.
fn stand_in_ids(conn: &Connection, rec: &PlayRecord, choices: &mut HashMap<String, Option<String>>) -> Result<(String, Option<String>)> {
    use crate::relink::{stand_in_id, title_mark};
    let mark = title_mark(&rec.item_type, &rec.item_name, rec.series_name.as_deref(), rec.season_number, rec.episode_number);
    let another_s = choices.get_mut(&rec.item_id).is_some_and(|first| *first.get_or_insert_with(|| mark.clone()) != mark);
    let item_id = if another_s { format!("{}:{mark}", rec.item_id) } else { stand_in_id(conn, rec.item_id.clone(), &mark)? };
    let Some(show) = &rec.series_id else { return Ok((item_id, None)) };
    // A show's key is as reusable as a title's. Nothing is remembered by it: the show is found by its name.
    let first: Option<Option<String>> = conn
        .prepare_cached("SELECT series_name FROM playbacks WHERE series_id = ?1 ORDER BY ended_at, id LIMIT 1")?
        .query_row([show], |r| r.get(0))
        .optional()?;
    let of = |name: Option<&str>| title_mark("Series", name.unwrap_or_default(), None, None, None);
    let mark = of(rec.series_name.as_deref());
    let series_id = if first.is_none_or(|name| of(name.as_deref()) == mark) { show.clone() } else { format!("{show}:{mark}") };
    Ok((item_id, Some(series_id)))
}

/// The id a title of the Plex server goes by here until it is attached to one of the library's: `plex:<its key>`, under
/// the server its history is imported into, like every id FinStats keeps.
fn stand_in(key: i64) -> String {
    crate::ids::from_first(&format!("{}{key}", crate::relink::STAND_IN))
}

/// The keys the owner located without saying which title was meant, as every choice was once kept.
fn untitled_choices(conn: &Connection) -> Result<HashMap<String, Option<String>>> {
    let keys: Vec<String> = conn.prepare("SELECT from_id FROM located")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut out = HashMap::new();
    for key in keys.into_iter().filter(|k| crate::relink::stand_in_key(k) == Some(k.as_str())) {
        if !crate::locate::named(conn, &key)? {
            out.insert(key, None);
        }
    }
    Ok(out)
}

/// The id a viewing is kept under, so that the same one is known when it comes again: `tautulli:<row id>`, unless that is
/// another play's here. A row id is a counter that every Tautulli begins at 1, so it says which play it is only beside
/// whose it is and when it began: with another person or start under it, the play has `tautulli:<row id>:<person>:<start>`.
/// Nothing is done to the play that has the plain one.
fn source_id(conn: &Connection, plain: String, user_id: &str, started_at: i64) -> Result<String> {
    let own = format!("{plain}:{user_id}:{started_at}");
    // First, or the same play would take the plain id once whatever had it is gone, and be here twice.
    if conn.prepare_cached("SELECT 1 FROM playbacks WHERE source_id = ?1")?.exists([&own])? {
        return Ok(own);
    }
    let there: Option<(String, i64)> =
        conn.prepare_cached("SELECT user_id, started_at FROM playbacks WHERE source_id = ?1")?.query_row([&plain], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(if there.is_none_or(|(user, at)| user == user_id && at == started_at) { plain } else { own })
}

/// One viewing: the rows of one `reference_id` and one title, added up as they are read, since a file may have any number
/// of them.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Viewing {
    /// Its first row, which says everything about it but how it went on.
    head: Session,
    /// When the row that stopped last did, and where that one left off.
    stopped: i64,
    view_offset_ms: Option<i64>,
    /// The seconds its rows ran, without the ones they were paused, and those.
    ran: i64,
    paused: i64,
}

impl Viewing {
    fn of(head: Session) -> Viewing {
        let mut v = Viewing { stopped: head.stopped, ..Default::default() };
        v.add(&head);
        v.head = head;
        v
    }

    /// Every number here is the file's, so nothing is added up into a wrap.
    fn add(&mut self, s: &Session) {
        if s.stopped >= self.stopped {
            (self.stopped, self.view_offset_ms) = (s.stopped, s.view_offset_ms);
        }
        self.ran = self.ran.saturating_add(s.stopped.saturating_sub(s.started).saturating_sub(s.paused).max(0));
        self.paused = self.paused.saturating_add(s.paused.min(s.stopped.saturating_sub(s.started).max(0)));
    }

    /// Whether `s` is another row of it.
    fn has(&self, s: &Session) -> bool {
        (self.head.reference_id, &self.head.media_type, self.head.rating_key) == (s.reference_id, &s.media_type, s.rating_key)
    }
}

/// A viewing as a play of `user` (Jellyfin id, Jellyfin name).
fn record(viewing: &Viewing, user: (&str, &str)) -> PlayRecord {
    let head = &viewing.head;
    let runtime_s = head.duration_ms.filter(|d| *d > 0).map(|d| d / 1000);
    let position_s = runtime_s.and(viewing.view_offset_ms).filter(|o| *o > 0).map(|o| o / 1000);
    let title = head.title.clone().unwrap_or_else(|| "Unknown".into());
    let (item_type, item_name, series_id, series_name) = match head.media_type.as_str() {
        "episode" => ("Episode", title, head.show_key.map(stand_in), head.show.clone()),
        // The year travels in the name, for `relink` to read: remakes share titles.
        _ => ("Movie", head.year.map_or(title.clone(), |y| format!("{title} ({y})")), None, None),
    };
    let (play_method, transcode) = served(head);
    PlayRecord {
        source: SOURCE,
        // The viewing's first row, which is its reference for every chain but one Plex began with a theme song
        // (`source_id` tells it from another Tautulli's row of the same number).
        source_id: Some(format!("tautulli:{}", head.id)),
        active: false,
        user_id: user.0.to_string(),
        user_name: user.1.to_string(),
        item_id: stand_in(head.rating_key.unwrap_or(head.reference_id)),
        item_name,
        item_type: item_type.into(),
        series_id,
        series_name,
        season_id: None,
        season_number: head.season.filter(|_| item_type == "Episode"),
        episode_number: head.episode.filter(|_| item_type == "Episode"),
        started_at: head.started,
        ended_at: viewing.stopped,
        // Nothing ran longer than the viewing.
        duration_s: viewing.ran.min(viewing.stopped.saturating_sub(head.started).max(0)),
        paused_s: viewing.paused,
        position_s,
        runtime_s,
        client: head.product.clone(),
        device_name: head.player.clone(),
        device_id: head.machine_id.clone(),
        app_version: head.product_version.clone(),
        remote_ip: head.ip.clone(),
        play_method,
        container: head.container.clone(),
        streams: head.streams.clone(),
        transcode,
        pause_count: 0,
        seek_count: 0,
        start_position_s: None,
        extra_type: None,
    }
}

/// The viewings of films and episodes by the `wired` Plex users, each handed to `each` once its last row has been read.
/// Nothing else in the backup is held, and no more than one viewing at a time.
fn read_viewings(t: &Connection, wired: &HashMap<i64, String>, mut each: impl FnMut(Viewing) -> Result<()>) -> Result<()> {
    let mut reading: Option<Viewing> = None;
    let mut stmt = t.prepare(&sessions_sql(t)?)?;
    let mut rows = stmt.query([wired_ids(wired)?])?;
    while let Some(r) = rows.next()? {
        let s = session_of(r)?;
        match &mut reading {
            Some(v) if v.has(&s) => v.add(&s),
            _ => {
                if let Some(done) = reading.replace(Viewing::of(s)) {
                    each(done)?;
                }
            }
        }
    }
    reading.map_or(Ok(()), each)
}

/// A viewing as it is kept aside, without what it does not say.
fn kept_aside(viewing: &Viewing) -> Result<Value> {
    fn said(v: &mut Value) {
        if let Value::Object(fields) = v {
            fields.retain(|_, v| !v.is_null());
            fields.values_mut().for_each(said);
        }
    }
    let mut v = serde_json::to_value(viewing)?;
    said(&mut v);
    Ok(v)
}

/// The wired Plex user ids, as the JSON array `WIRED` reads.
fn wired_ids(wired: &HashMap<i64, String>) -> Result<String> {
    Ok(serde_json::to_string(&wired.keys().collect::<Vec<_>>())?)
}

/// Blocking. Imports the viewings of the wired Plex users in one transaction, so a failed import leaves the database
/// exactly as it was.
pub fn run(db: &Db, path: &Path, wires: &[Wire], tasks: Option<&Tasks>) -> Result<ImportResult> {
    let report = crate::import::reporter(tasks, TASK);
    report(&crate::i18n::t("server.tautulli.reading_backup", &[]), Some(0.02));
    let t = open(path)?;
    // A connection of the pool for this one question and no longer: reading the backup may take as long as `READ_WITHIN`,
    // and the pool has one connection for the collector and five for everybody's pages ("Database" 2).
    let (map, names) = wired(&*db.conn()?, &t, wires)?.map_err(|e| anyhow::anyhow!(e))?;
    let mut res = ImportResult { users_wired: map.len() as u64, ..Default::default() };

    // The backup is read whole before the write lock is taken: it is somebody else's file, and however long reading it
    // takes, nobody else's write should wait on it. One viewing is one reference and one title: Plex plays a show's
    // theme while the show is open, and Tautulli chains the episode that follows onto it. The viewings are kept aside on
    // disk, as the other importers' rows are: held in memory, they took what the file's author wanted them to.
    let mut spool = crate::import::Spool::beside(path)?;
    read_viewings(&t, &map, |v| spool.push("viewing", kept_aside(&v)?))?;
    (res.not_wired, res.other_media) = left_out(&t, &wired_ids(&map)?)?;
    drop(t);

    // Somebody else's copies of these viewings, for the owner to say what becomes of them.
    let wrong = std::cell::RefCell::new(Vec::<i64>::new());
    let rows = |tx: &Connection, settings: &crate::state::Settings, res: &mut ImportResult| {
        let mut choices = untitled_choices(tx)?;
        let kept = spool.kept();
        for (seen, row) in spool.rows()?.enumerate() {
            let viewing: Viewing = serde_json::from_value(row?.1)?;
            let head = &viewing.head;
            match map.get(&head.user_id) {
                None => res.not_wired += 1,
                Some(_) if !matches!(head.media_type.as_str(), "movie" | "episode") || head.live => res.other_media += 1,
                Some(id) => {
                    let mut rec = record(&viewing, (id, &names[id]));
                    if !rec.could_have_run() {
                        res.unreadable_rows += 1;
                        continue;
                    }
                    (rec.item_id, rec.series_id) = stand_in_ids(tx, &rec, &mut choices)?;
                    wrong.borrow_mut().extend(elsewhere(tx, rec.source_id.as_deref().unwrap_or_default(), &rec.user_id, rec.started_at)?);
                    rec.source_id = rec.source_id.take().map(|id| source_id(tx, id, &rec.user_id, rec.started_at)).transpose()?;
                    match rec.insert_imported(tx, settings.merge_window_s)? {
                        Some(_) => res.plays_imported += 1,
                        None if extend(tx, &rec)? => res.plays_extended += 1,
                        None => res.plays_skipped += 1,
                    }
                }
            }
            if (seen + 1) % 200 == 0 {
                report(&crate::i18n::t("server.import.importing_history", &[]), Some(0.05 + 0.9 * (seen + 1) as f64 / kept.max(1) as f64));
            }
        }
        Ok(())
    };
    // Counted once the plays are attached to their titles: a copy that turned out to be a double is gone by then.
    let settled = |tx: &Connection, res: &mut ImportResult| {
        crate::db::set_setting(tx, MISPLACED_KEY, &serde_json::to_string(&*wrong.borrow())?)?;
        res.misplaced = misplaced(tx)? as u64;
        Ok(())
    };
    crate::import::write_history(db, "the Tautulli import", res, &report, rows, settled)
}

impl crate::import::PlayCounts for ImportResult {
    fn play_counts(&mut self) -> (&mut u64, &mut u64) {
        (&mut self.plays_imported, &mut self.plays_skipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A Tautulli database as a backup holds one, with the columns this reads and the secrets it must leave alone.
    fn backup(dir: &Path) -> PathBuf {
        let path = dir.join("tautulli.db");
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "CREATE TABLE version_info (key TEXT UNIQUE, value TEXT);
             INSERT INTO version_info VALUES ('version', 'v2.18.2');
             CREATE TABLE users (id INTEGER PRIMARY KEY, user_id INTEGER UNIQUE, username TEXT, friendly_name TEXT, email TEXT,
                 user_token TEXT, server_token TEXT, is_active INTEGER DEFAULT 1, deleted_user INTEGER DEFAULT 0);
             INSERT INTO users(user_id, username, friendly_name, email, user_token, server_token) VALUES
                 (101, 'alice.plex', 'Alice', 'alice@example.com', 'SECRET-TOKEN-A', 'SERVER-TOKEN-A'),
                 (102, 'bob_plex', NULL, 'bob@example.com', 'SECRET-TOKEN-B', 'SERVER-TOKEN-B'),
                 (103, 'carol', 'Carol', 'carol@example.com', 'SECRET-TOKEN-C', 'SERVER-TOKEN-C');
             CREATE TABLE session_history (id INTEGER PRIMARY KEY AUTOINCREMENT, reference_id INTEGER, started INTEGER, stopped INTEGER,
                 rating_key INTEGER, user_id INTEGER, user TEXT, ip_address TEXT, paused_counter INTEGER DEFAULT 0, player TEXT, product TEXT,
                 product_version TEXT, platform TEXT, platform_version TEXT, machine_id TEXT, parent_rating_key INTEGER,
                 grandparent_rating_key INTEGER, media_type TEXT, section_id INTEGER, view_offset INTEGER DEFAULT 0);
             CREATE TABLE session_history_metadata (id INTEGER PRIMARY KEY, rating_key INTEGER, parent_rating_key INTEGER,
                 grandparent_rating_key INTEGER, title TEXT, parent_title TEXT, grandparent_title TEXT, full_title TEXT, media_index INTEGER,
                 parent_media_index INTEGER, media_type TEXT, year INTEGER, duration INTEGER DEFAULT 0, guid TEXT, live INTEGER DEFAULT 0);
             CREATE TABLE session_history_media_info (id INTEGER PRIMARY KEY, rating_key INTEGER, video_decision TEXT, audio_decision TEXT,
                 transcode_decision TEXT, duration INTEGER DEFAULT 0, container TEXT, bitrate INTEGER, width INTEGER, height INTEGER,
                 video_bit_depth INTEGER, video_codec TEXT, video_dynamic_range TEXT, audio_codec TEXT, audio_channels INTEGER,
                 audio_language_code TEXT, subtitle_codec TEXT, subtitle_language TEXT, transcode_container TEXT, transcode_video_codec TEXT,
                 transcode_audio_codec TEXT, transcode_audio_channels INTEGER, transcode_width INTEGER, transcode_height INTEGER,
                 transcode_hw_encode_title TEXT, stream_video_decision TEXT, stream_audio_decision TEXT, stream_bitrate INTEGER);",
        )
        .unwrap();
        path
    }

    /// When the sessions below were played: their times are seconds after it. An import takes nothing from before 1990.
    const T0: i64 = 1_790_000_000;

    /// One session row, its metadata and its media info. `reference` 0 starts a viewing of its own.
    #[allow(clippy::too_many_arguments)]
    fn session(c: &Connection, reference: i64, user: i64, kind: &str, rating_key: i64, title: &str, show: Option<(&str, i64, i64, i64)>, year: Option<i64>, started: i64, stopped: i64, paused: i64, offset_ms: i64, duration_ms: i64, decision: &str) -> i64 {
        let (show_title, show_key, season, episode) = match show {
            Some((t, k, s, e)) => (Some(t), Some(k), Some(s), Some(e)),
            None => (None, None, None, None),
        };
        c.execute(
            "INSERT INTO session_history(reference_id, started, stopped, rating_key, user_id, user, ip_address, paused_counter, player, product,
                 product_version, platform, machine_id, grandparent_rating_key, media_type, view_offset)
             VALUES (?1, ?2, ?3, ?4, ?5, 'plex-name', '192.168.1.10', ?6, 'Living Room TV', 'Plex for LG', '8.40.0', 'webOS', 'MACHINE-1', ?7, ?8, ?9)",
            params![reference, T0 + started, T0 + stopped, rating_key, user, paused, show_key, kind, offset_ms],
        )
        .unwrap();
        let id = c.last_insert_rowid();
        if reference == 0 {
            c.execute("UPDATE session_history SET reference_id = id WHERE id = ?1", [id]).unwrap();
        }
        c.execute(
            "INSERT INTO session_history_metadata(id, rating_key, grandparent_rating_key, title, grandparent_title, media_index, parent_media_index, media_type, year, duration, guid)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'plex://thing/1')",
            params![id, rating_key, show_key, title, show_title, episode, season, kind, year, duration_ms],
        )
        .unwrap();
        let (stream_video, stream_audio) = match decision {
            "copy" => ("copy", "copy"),
            "transcode" => ("copy", "transcode"),
            _ => ("direct play", "direct play"),
        };
        c.execute(
            "INSERT INTO session_history_media_info(id, rating_key, transcode_decision, container, bitrate, width, height, video_codec, video_dynamic_range,
                 audio_codec, audio_channels, audio_language_code, transcode_video_codec, transcode_audio_codec, transcode_container, stream_video_decision, stream_audio_decision)
             VALUES (?1, ?2, ?3, 'mkv', 8000, 1920, 1080, 'h264', 'SDR', 'eac3', 6, 'eng', 'h264', 'aac', 'mpegts', ?4, ?5)",
            params![id, rating_key, decision, stream_video, stream_audio],
        )
        .unwrap();
        id
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("finstats-tautulli-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The backup is somebody else's file, and the import keeps its slot for as long as reading it takes: a table the import
    /// reads may only be a table, never a view (a recursive one never ends) or a virtual table, and SQLite reads the file
    /// defensively, trusting nothing in its schema.
    #[test]
    fn a_backup_whose_tables_are_not_plain_tables_is_refused() {
        let dir = temp("not-plain");
        let path = backup(&dir);
        let t = open(&path).unwrap();
        let on: i64 = t.query_row("PRAGMA trusted_schema", [], |r| r.get(0)).unwrap();
        assert_eq!(on, 0, "the schema is trusted");
        assert!(t.db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE).unwrap(), "not defensive");
        drop(t);
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "DROP TABLE session_history_media_info;
             CREATE VIEW session_history_media_info AS WITH RECURSIVE r(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM r) SELECT x AS id FROM r;",
        )
        .unwrap();
        drop(c);
        assert!(open(&path).is_err(), "a view stood in for a table");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A generated column runs an expression on every row read, and with the schema untrusted SQLite still allows the
    /// innocuous built-ins in one: `printf('%.*c', 200000000, 'x')` made 200 MB a row from an 8 KB file. A table the
    /// import reads may have no generated or hidden column.
    #[test]
    fn a_backup_with_a_generated_column_is_refused() {
        let dir = temp("generated");
        let path = backup(&dir);
        let c = Connection::open(&path).unwrap();
        c.execute_batch("ALTER TABLE session_history_metadata ADD COLUMN heavy INTEGER GENERATED ALWAYS AS (length(printf('%.*c', 200000000, 'x'))) VIRTUAL;").unwrap();
        drop(c);
        assert!(open(&path).is_err(), "a generated column was read");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The three tables are joined on `id`, which Tautulli keeps unique: a file where it is not made the join the product
    /// of the copies (a thousand rows of one id in each, a billion rows read), and the process ran out of memory.
    #[test]
    fn a_backup_whose_ids_repeat_is_refused() {
        for table in ["session_history", "session_history_metadata", "session_history_media_info"] {
            let dir = temp(&format!("repeat-{table}"));
            let path = backup(&dir);
            {
                let c = Connection::open(&path).unwrap();
                session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
                c.execute_batch(&format!(
                    "CREATE TABLE copy AS SELECT * FROM {table}; DROP TABLE {table}; CREATE TABLE {table} AS SELECT * FROM copy;
                     INSERT INTO {table} SELECT * FROM copy; DROP TABLE copy;"
                ))
                .unwrap();
            }
            assert!(open(&path).is_err(), "{table} repeats an id");
            let db = finstats(&dir);
            assert!(run(&db, &path, &[wire(101, "ja")], None).is_err());
            assert!(plays(&db).is_empty());
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// The three tables are joined on ids Tautulli keeps as integers. Kept as text in one of them, no index SQLite has or
    /// would make fits the join, so every row of the history read that whole table: 20,000 rows took a minute, 200,000 an
    /// hour and a half, with no other import or restore until then.
    #[test]
    fn a_backup_joined_on_text_ids_is_refused() {
        for table in ["session_history", "session_history_metadata", "session_history_media_info"] {
            let dir = temp(&format!("text-ids-{table}"));
            let path = backup(&dir);
            assert!(open(&path).is_ok());
            Connection::open(&path).unwrap().execute_batch(&format!("ALTER TABLE {table} RENAME COLUMN id TO old; ALTER TABLE {table} ADD COLUMN id TEXT;")).unwrap();
            assert!(open(&path).is_err(), "{table}");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// Whatever else a file holds that makes SQLite's reading of it endless, it is given up: the import keeps its slot, and
    /// FinStats cannot stop, until it ends.
    ///
    /// No clock is read here. Only the endless query waits for the limit, and it ends in an error however late a busy
    /// machine lets the limit come: opened with 200 ms to spare, the opening's own checks ran against the same limit, and
    /// a stall during them failed the test for a backup that was never slow.
    #[test]
    fn reading_a_backup_ends_at_its_limit() {
        let endless = "WITH RECURSIVE r(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM r) SELECT COUNT(*) FROM r WHERE x < 0";
        let plain = Connection::open_in_memory().unwrap();
        let _open = stop_after(&plain, std::time::Duration::from_millis(50));
        // Again, since one that ends by itself leaves the next to be stopped too.
        for _ in 0..2 {
            assert!(plain.query_row(endless, [], |r| r.get::<_, i64>(0)).is_err());
        }
        // A backup is opened with that limit, counted from its opening: with none left, either its opening is what
        // ends, or the first thing asked of it.
        let dir = temp("limit");
        if let Ok(t) = open_within(&backup(&dir), std::time::Duration::ZERO) {
            assert!(t.query_row(endless, [], |r| r.get::<_, i64>(0)).is_err());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The board reads the history once for every Plex user together: asked again for each user, as it was, a file of many
    /// users and a long history (no index to help, since the file is somebody else's) took their product in steps.
    #[test]
    fn the_board_reads_the_history_once_not_once_per_person() {
        let dir = temp("board-plan");
        let t = open(&backup(&dir)).unwrap();
        let plan: Vec<String> = t.prepare(&format!("EXPLAIN QUERY PLAN {}", plex_users_sql(&t).unwrap())).unwrap().query_map([], |r| r.get(3)).unwrap().map(Result::unwrap).collect();
        assert!(!plan.iter().any(|p| p.contains("CORRELATED")), "{plan:#?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Text is read only as far as anything here could use it: a title of a megabyte is one of a thousand characters.
    #[test]
    fn a_text_far_longer_than_any_title_is_read_only_in_part() {
        let dir = temp("long-text");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            let id = session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, None, 1000, 1600, 0, 600_000, 600_000, "direct play");
            c.execute("UPDATE session_history_metadata SET title = ?1 WHERE id = ?2", params!["x".repeat(1_000_000), id]).unwrap();
            c.execute("UPDATE session_history SET player = ?1 WHERE id = ?2", params!["y".repeat(1_000_000), id]).unwrap();
            c.execute("UPDATE users SET friendly_name = ?1 WHERE user_id = 101", ["z".repeat(1_000_000)]).unwrap();
        }
        let alice = plex_users(&open(&path).unwrap()).unwrap().into_iter().find(|u| u.id == 101).unwrap();
        assert_eq!(alice.name.chars().count(), TEXT_MAX);
        let db = finstats(&dir);
        assert_eq!(run(&db, &path, &[wire(101, "ja")], None).unwrap().plays_imported, 1);
        let (name, device): (String, String) = db.conn().unwrap().query_row("SELECT item_name, device_name FROM playbacks", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((name.chars().count(), device.chars().count()), (TEXT_MAX, TEXT_MAX));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// FinStats with two Jellyfin users and a little library.
    fn finstats(dir: &Path) -> Db {
        let db = Db::open(&dir.join("finstats.db")).unwrap();
        db.conn()
            .unwrap()
            .execute_batch(
                "INSERT INTO users(id, name, updated_at) VALUES ('1:ja', 'alice', 1), ('1:jb', 'bobby', 1);
                 INSERT INTO items(id, type, name, production_year, runtime_s, updated_at) VALUES ('1:film1', 'Movie', 'Big Buck Bunny', 2008, 600, 1),
                    ('1:show1', 'Series', 'Low Orbit', 2021, NULL, 1);
                 INSERT INTO items(id, type, name, series_id, parent_index_number, index_number, runtime_s, updated_at) VALUES
                    ('1:ep11', 'Episode', 'Pilot', '1:show1', 1, 1, 1800, 1);",
            )
            .unwrap();
        db
    }

    fn wire(plex: i64, jellyfin: &str) -> Wire {
        Wire { plex_user_id: plex, jellyfin_user_id: jellyfin.into() }
    }

    type Row = (String, String, String, String, Option<String>, Option<i64>, Option<i64>, i64, i64, i64, i64, Option<i64>, Option<i64>, String);
    fn plays(db: &Db) -> Vec<Row> {
        db.conn()
            .unwrap()
            .prepare(
                "SELECT user_id, user_name, item_id, item_name, series_id, season_number, episode_number, started_at, ended_at, duration_s, paused_s,
                        position_s, runtime_s, play_method FROM playbacks ORDER BY started_at",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?, r.get(13)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// A directory entry naming more bytes than the directory has panicked on the slice, and the panic skipped the clean-up
    /// that removes the upload, which holds every Plex user's tokens. Damaged is said as damaged.
    #[test]
    fn a_zip_whose_directory_runs_short_is_damaged_not_a_panic() {
        let mut bytes = vec![0u8; 46];
        bytes[..4].copy_from_slice(&0x0201_4b50u32.to_le_bytes());
        bytes[28..30].copy_from_slice(&1000u16.to_le_bytes()); // a name of 1,000 bytes, in a directory of 46
        let mut end = vec![0u8; 22];
        end[..4].copy_from_slice(&0x0605_4b50u32.to_le_bytes());
        end[10..12].copy_from_slice(&1u16.to_le_bytes());
        end[12..16].copy_from_slice(&46u32.to_le_bytes());
        bytes.extend(end);
        let path = std::env::temp_dir().join(format!("finstats-short-zip-{}", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let err = zip_entry(&mut std::fs::File::open(&path).unwrap()).err().expect("a damaged zip was read");
        assert!(err.to_string().contains("damaged"), "{err}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_board_names_each_plex_user_and_counts_what_would_come_never_a_token_or_an_address() {
        let dir = temp("board");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            let first = session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
            session(&c, first, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 2000, 2100, 0, 600_000, 600_000, "direct play");
            session(&c, 0, 101, "track", 9, "A Song", None, None, 3000, 3200, 0, 0, 200_000, "direct play");
            session(&c, 0, 102, "episode", 11, "Pilot", Some(("Low Orbit", 10, 1, 1)), Some(2021), 5000, 6800, 0, 1_800_000, 1_800_000, "transcode");
        }
        let users = plex_users(&open(&path).unwrap()).unwrap();
        assert_eq!(users, vec![
            PlexUser { id: 101, name: "Alice".into(), plays: 1, first_at: Some(T0 + 1000), last_at: Some(T0 + 3200) },
            PlexUser { id: 102, name: "bob_plex".into(), plays: 1, first_at: Some(T0 + 5000), last_at: Some(T0 + 6800) },
            PlexUser { id: 103, name: "Carol".into(), plays: 0, first_at: None, last_at: None },
        ], "a viewing of several rows is one, music is not counted, and somebody who never played is still on the board");
        let said = serde_json::to_string(&users).unwrap();
        for secret in ["SECRET", "SERVER-TOKEN", "@example.com"] {
            assert!(!said.contains(secret), "the board said {secret}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The board says what an import would bring, by the import's own rule for what one viewing is: two episodes chained
    /// under one reference are two, and Live TV and a row with no times are none.
    #[test]
    fn the_board_counts_exactly_the_viewings_an_import_brings() {
        let dir = temp("board-count");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            let first = session(&c, 0, 101, "episode", 11, "Pilot", Some(("Low Orbit", 10, 1, 1)), Some(2021), 1000, 2800, 0, 1_800_000, 1_800_000, "direct play");
            session(&c, first, 101, "episode", 12, "Liftoff", Some(("Low Orbit", 10, 1, 2)), Some(2021), 2800, 4600, 0, 1_800_000, 1_800_000, "direct play");
            let channel = session(&c, 0, 101, "movie", 13, "A Film on a Channel", None, Some(2008), 9000, 9600, 0, 0, 600_000, "direct play");
            c.execute("UPDATE session_history_metadata SET live = 1 WHERE id = ?1", [channel]).unwrap();
            let untimed = session(&c, 0, 101, "movie", 14, "Sintel", None, Some(2010), 12_000, 12_600, 0, 0, 600_000, "direct play");
            c.execute("UPDATE session_history SET stopped = NULL WHERE id = ?1", [untimed]).unwrap();
        }
        let said = plex_users(&open(&path).unwrap()).unwrap()[0].plays;
        let res = run(&finstats(&dir), &path, &[wire(101, "ja")], None).unwrap();
        assert_eq!((said as u64, res.plays_imported), (2, 2));
        // A backup from a Tautulli that did not keep whether a play was live still has a board.
        Connection::open(&path).unwrap().execute_batch("ALTER TABLE session_history_metadata DROP COLUMN live").unwrap();
        assert_eq!(plex_users(&open(&path).unwrap()).unwrap()[0].plays, 3);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A user row with no user id, or with a name or a time no Tautulli writes, is somebody the board cannot show: it is
    /// left off, and the board still comes for everybody else.
    #[test]
    fn a_user_row_that_cannot_be_read_is_left_off_the_board() {
        let dir = temp("unreadable-user");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
            c.execute_batch(
                "INSERT INTO users(user_id, username, friendly_name) VALUES (NULL, 'nobody', 'Nobody');
                 UPDATE users SET friendly_name = x'00ff', username = x'00ff' WHERE user_id = 103;",
            )
            .unwrap();
            c.execute("INSERT INTO session_history(reference_id, started, stopped, user_id, user, media_type) VALUES (77, 'soon', 'later', 104, x'00ff', 'movie')", []).unwrap();
        }
        let users = plex_users(&open(&path).unwrap()).unwrap();
        let ids: Vec<i64> = users.iter().map(|u| u.id).collect();
        assert_eq!(ids.iter().filter(|id| [101, 102].contains(id)).count(), 2, "{users:?}");
        assert!(users.iter().all(|u| u.name != "Nobody"), "{users:?}");
        let db = finstats(&dir);
        assert!(board(&db, &path).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_wire_must_name_somebody_on_each_side_and_a_plex_user_may_have_only_one() {
        let plex: HashSet<i64> = [101, 102, 103].into();
        let jellyfin: HashSet<String> = ["1:ja".to_string(), "1:jb".to_string()].into();
        let ok = check_wires(&[wire(101, "ja"), wire(102, "ja")], &plex, &jellyfin).unwrap();
        assert_eq!(ok, HashMap::from([(101, "1:ja".to_string()), (102, "1:ja".to_string())]), "two Plex users into one Jellyfin user");
        assert!(check_wires(&[], &plex, &jellyfin).is_err(), "nothing wired: nothing to import");
        assert!(check_wires(&[wire(101, "ja"), wire(101, "jb")], &plex, &jellyfin).is_err(), "one Plex user into two");
        assert!(check_wires(&[wire(999, "ja")], &plex, &jellyfin).is_err(), "a Plex user the backup does not have");
        assert!(check_wires(&[wire(101, "nobody")], &plex, &jellyfin).is_err(), "a Jellyfin user this server does not have");
    }

    #[test]
    fn a_resumed_viewing_is_one_play_and_only_wired_people_come_in() {
        let dir = temp("viewings");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            // alice watches Big Buck Bunny in two sittings: 400 s with 100 s paused, then 150 s more, stopping at 9:00.
            let first = session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1500, 100, 400_000, 600_000, "direct play");
            session(&c, first, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 2000, 2150, 0, 540_000, 600_000, "direct play");
            session(&c, 0, 101, "track", 9, "A Song", None, None, 3000, 3200, 0, 0, 200_000, "direct play");
            session(&c, 0, 103, "movie", 1, "Big Buck Bunny", None, Some(2008), 4000, 4600, 0, 600_000, 600_000, "direct play");
        }
        let db = finstats(&dir);
        let res = run(&db, &path, &[wire(101, "ja")], None).unwrap();
        assert_eq!(res, ImportResult { plays_imported: 1, plays_skipped: 0, not_wired: 1, other_media: 1, users_wired: 1, ..Default::default() });
        let got = plays(&db);
        assert_eq!(got.len(), 1);
        let p = &got[0];
        assert_eq!((p.0.as_str(), p.1.as_str()), ("1:ja", "alice"), "the play is the Jellyfin user's, by their Jellyfin name");
        assert_eq!((p.7, p.8, p.9, p.10), (T0 + 1000, T0 + 2150, 550, 100), "first start to last stop; the time it ran, without the pause");
        assert_eq!((p.11, p.12), (Some(540), Some(600)), "stopped where the last sitting left off, in a film of ten minutes");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Only the rows that can come in are held while the backup is read: a file is mostly other people's history, and
    /// music and the like, and the import held every row of it at once before it looked at whose it was.
    #[test]
    fn only_the_rows_of_wired_people_and_of_films_and_episodes_are_held() {
        let dir = temp("held");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            let first = session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1500, 0, 400_000, 600_000, "direct play");
            session(&c, first, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 2000, 2150, 0, 540_000, 600_000, "direct play");
            session(&c, 0, 101, "episode", 11, "Pilot", Some(("Low Orbit", 10, 1, 1)), Some(2021), 2500, 2800, 0, 0, 1_800_000, "direct play");
            for i in 0..50 {
                session(&c, 0, 101, "track", 9, "A Song", None, None, 3000 + i, 3001 + i, 0, 0, 200_000, "direct play");
                session(&c, 0, 103, "movie", 1, "Big Buck Bunny", None, Some(2008), 4000 + i, 4600 + i, 0, 600_000, 600_000, "direct play");
            }
        }
        let t = open(&path).unwrap();
        // One viewing is held at a time, however many rows it has, and handed on once its last one was read.
        let mut held: Vec<(i64, String, i64)> = vec![];
        read_viewings(&t, &HashMap::from([(101, "ja".to_string())]), |v| {
            held.push((v.head.user_id, v.head.media_type, v.ran));
            Ok(())
        })
        .unwrap();
        assert_eq!(held, vec![(101, "movie".into(), 650), (101, "episode".into(), 300)]);
        drop(t);
        let db = finstats(&dir);
        let res = run(&db, &path, &[wire(101, "ja")], None).unwrap();
        assert_eq!((res.plays_imported, res.not_wired, res.other_media), (2, 50, 50), "what was left out is still counted");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A backup names the people of one Plex server. Two million of them, ten megabytes zipped, were 3.5 GB of memory on the
    /// upload alone, and again every time the board was drawn: past any number a server has, the file is refused.
    #[test]
    fn a_backup_of_more_people_than_any_server_has_is_refused() {
        for rows in ["INSERT INTO users(user_id, username) SELECT 1000 + i, 'x' FROM k", "INSERT INTO session_history(reference_id, started, stopped, user_id, media_type) SELECT i, 1, 2, 1000 + i, 'movie' FROM k"] {
            let dir = temp("crowd");
            let path = backup(&dir);
            Connection::open(&path).unwrap().execute_batch(&format!("WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < {}) {rows};", PEOPLE_MAX + 1)).unwrap();
            assert!(plex_users(&open(&path).unwrap()).is_err(), "{rows}");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_title_on_the_server_is_attached_and_one_that_is_not_keeps_its_name_until_it_comes() {
        let dir = temp("titles");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
            session(&c, 0, 101, "movie", 2, "Sintel", None, Some(2010), 2000, 2600, 0, 600_000, 888_000, "direct play");
            session(&c, 0, 101, "episode", 11, "Pilot", Some(("Low Orbit", 10, 1, 1)), Some(2021), 3000, 4800, 0, 1_800_000, 1_800_000, "direct play");
            session(&c, 0, 101, "episode", 12, "Liftoff", Some(("Low Orbit", 10, 1, 2)), Some(2021), 5000, 6800, 0, 1_800_000, 1_800_000, "direct play");
        }
        let db = finstats(&dir);
        run(&db, &path, &[wire(101, "ja")], None).unwrap();
        type Named = (String, String, Option<String>, Option<i64>, Option<i64>);
        let got: Vec<Named> = plays(&db).into_iter().map(|p| (p.2, p.3, p.4, p.5, p.6)).collect();
        assert_eq!(got, vec![
            ("1:film1".into(), "Big Buck Bunny".into(), None, None, None),
            ("1:plex:2".into(), "Sintel (2010)".into(), None, None, None),
            ("1:ep11".into(), "Pilot".into(), Some("1:show1".into()), Some(1), Some(1)),
            ("1:plex:12".into(), "Liftoff".into(), Some("1:plex:10".into()), Some(1), Some(2)),
        ], "on the server: attached; not yet: named so that a library read attaches it when it comes");

        // Sintel arrives, and the next library read finds it.
        db.conn().unwrap().execute_batch("INSERT INTO items(id, type, name, production_year, updated_at) VALUES ('1:sintel', 'Movie', 'Sintel', 2010, 2)").unwrap();
        crate::sync::backfill_playbacks(&db.conn().unwrap()).unwrap();
        assert_eq!(plays(&db)[1].2, "1:sintel");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A Plex library built again counts its rating keys from the start, while Tautulli keeps the history: one key is then
    /// two titles. Each play is of its own title, however many share its key: both films became the later one, and two
    /// episodes became a season and an episode number neither of them had.
    #[test]
    fn two_titles_that_share_a_rating_key_each_keep_their_own_plays() {
        let dir = temp("shared-key");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            session(&c, 0, 101, "movie", 12, "Big Buck Bunny", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
            session(&c, 0, 101, "movie", 12, "Sintel", None, Some(2010), 2000, 2600, 0, 600_000, 888_000, "direct play");
            session(&c, 0, 101, "episode", 20, "Pilot", Some(("Low Orbit", 10, 1, 1)), Some(2021), 3000, 4800, 0, 1_800_000, 1_800_000, "direct play");
            session(&c, 0, 101, "episode", 20, "Harvest", Some(("Kelp Farm", 10, 3, 2)), Some(2019), 5000, 6800, 0, 1_800_000, 1_800_000, "direct play");
            // Neither of these is on the server.
            session(&c, 0, 101, "movie", 30, "Elephants Dream", None, Some(2006), 7000, 7600, 0, 600_000, 600_000, "direct play");
            session(&c, 0, 101, "movie", 30, "Cosmos Laundromat", None, Some(2015), 8000, 8600, 0, 600_000, 600_000, "direct play");
        }
        let db = finstats(&dir);
        db.conn().unwrap().execute_batch(
            "INSERT INTO items(id, type, name, production_year, updated_at) VALUES ('1:sintel', 'Movie', 'Sintel', 2010, 1), ('1:kelp', 'Series', 'Kelp Farm', 2019, 1);
             INSERT INTO items(id, type, name, series_id, parent_index_number, index_number, updated_at) VALUES ('1:kelp32', 'Episode', 'Harvest', '1:kelp', 3, 2, 1);",
        ).unwrap();
        assert_eq!(run(&db, &path, &[wire(101, "ja")], None).unwrap().plays_imported, 6);
        let got: Vec<(String, String)> = plays(&db).into_iter().map(|p| (p.2, p.3)).collect();
        let at = |n: usize| (got[n].0.as_str(), got[n].1.as_str());
        assert_eq!([at(0), at(1), at(2), at(3)], [("1:film1", "Big Buck Bunny"), ("1:sintel", "Sintel"), ("1:ep11", "Pilot"), ("1:kelp32", "Harvest")]);
        assert_eq!((at(4).1, at(5).1), ("Elephants Dream (2006)", "Cosmos Laundromat (2015)"));
        assert_eq!(got[4].0, "1:plex:30", "the first title of a key has the id it always had");
        assert!(got[5].0.starts_with("1:plex:30:"), "and another title an id of its own: {}", got[5].0);
        // Twice is once, and a later viewing of either goes where the earlier one went.
        assert_eq!(run(&db, &path, &[wire(101, "ja")], None).unwrap().plays_imported, 0);
        {
            let c = Connection::open(&path).unwrap();
            session(&c, 0, 101, "movie", 30, "Elephants Dream", None, Some(2006), 9000, 9600, 0, 600_000, 600_000, "direct play");
            session(&c, 0, 101, "movie", 30, "Cosmos Laundromat", None, Some(2015), 10_000, 10_600, 0, 600_000, 600_000, "direct play");
        }
        assert_eq!(run(&db, &path, &[wire(101, "ja")], None).unwrap().plays_imported, 2);
        let again: Vec<String> = plays(&db).into_iter().map(|p| p.2).collect();
        assert_eq!((&again[6], &again[7]), (&got[4].0, &got[5].0));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A choice made before choices knew their title is the key's alone. It stays with the title the key had first; a
    /// title the key was given later is not moved there with it.
    #[test]
    fn a_remembered_choice_stays_with_the_title_it_was_made_for() {
        let dir = temp("choice");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            session(&c, 0, 101, "movie", 12, "Rabbit Film", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
            session(&c, 0, 101, "movie", 12, "Sintel", None, Some(2010), 2000, 2600, 0, 600_000, 888_000, "direct play");
        }
        let db = finstats(&dir);
        db.conn().unwrap().execute_batch("INSERT INTO located(from_id, to_id, at, by) VALUES ('1:plex:12', '1:film1', 1, '1:ja')").unwrap();
        run(&db, &path, &[wire(101, "ja")], None).unwrap();
        let got: Vec<(String, String)> = plays(&db).into_iter().map(|p| (p.2, p.3)).collect();
        assert_eq!(got[0], ("1:film1".into(), "Big Buck Bunny".into()), "the remembered choice");
        assert_eq!(got[1].1, "Sintel (2010)", "another title under the same key");
        // The first title's plays have moved and are only skipped now, and the key is still not another's.
        {
            let c = Connection::open(&path).unwrap();
            session(&c, 0, 101, "movie", 12, "Elephants Dream", None, Some(2006), 3000, 3600, 0, 600_000, 600_000, "direct play");
            session(&c, 0, 101, "movie", 12, "Rabbit Film", None, Some(2008), 4000, 4600, 0, 600_000, 600_000, "direct play");
        }
        db.conn().unwrap().execute_batch("UPDATE playbacks SET item_id = 'elsewhere' WHERE item_id LIKE '1:plex:%'").unwrap();
        assert_eq!(run(&db, &path, &[wire(101, "ja")], None).unwrap().plays_imported, 2);
        let names: Vec<String> = plays(&db).into_iter().map(|p| p.3).collect();
        assert_eq!(names[2..], ["Elephants Dream (2006)", "Big Buck Bunny"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn how_a_play_was_served_is_read_as_finstats_reads_its_own() {
        let dir = temp("served");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
            session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 3000, 3600, 0, 600_000, 600_000, "copy");
            session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 5000, 5600, 0, 600_000, 600_000, "transcode");
        }
        let db = finstats(&dir);
        run(&db, &path, &[wire(101, "ja")], None).unwrap();
        let methods: Vec<String> = plays(&db).into_iter().map(|p| p.13).collect();
        assert_eq!(methods, ["DirectPlay", "DirectStream", "Transcode"], "a copy of both is a direct stream; converting the sound is a transcode");
        let c = db.conn().unwrap();
        let (client, device, ip, codec, transcode): (String, String, String, String, Option<String>) = c
            .query_row("SELECT client, device_name, remote_ip, video_codec, transcode FROM playbacks WHERE play_method = 'Transcode'", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .unwrap();
        assert_eq!((client.as_str(), device.as_str(), ip.as_str(), codec.as_str()), ("Plex for LG", "Living Room TV", "192.168.1.10", "h264"));
        let t: Value = serde_json::from_str(&transcode.unwrap()).unwrap();
        assert_eq!((t["is_video_direct"].as_bool(), t["is_audio_direct"].as_bool(), t["audio_codec"].as_str()), (Some(true), Some(false), Some("aac")));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Plex plays a show's theme while the show is open, and Tautulli chains the episode that follows onto it: one
    /// reference, a track and then an episode. The episode is a viewing of its own, not music.
    #[test]
    fn an_episode_chained_onto_its_theme_song_is_still_an_episode() {
        let dir = temp("theme");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            let theme = session(&c, 0, 101, "track", 9, "Low Orbit Theme", None, None, 1000, 1030, 0, 30_000, 30_000, "direct play");
            session(&c, theme, 101, "episode", 11, "Pilot", Some(("Low Orbit", 10, 1, 1)), Some(2021), 1030, 2830, 0, 1_800_000, 1_800_000, "direct play");
        }
        assert_eq!(plex_users(&open(&path).unwrap()).unwrap()[0].plays, 1, "the board counts it");
        let db = finstats(&dir);
        let res = run(&db, &path, &[wire(101, "ja")], None).unwrap();
        assert_eq!((res.plays_imported, res.other_media), (1, 1), "the episode comes in, the theme does not");
        assert_eq!(plays(&db)[0].2, "1:ep11");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Tautulli writes an empty string where it has no number, and some numbers as text: both are read for what they say.
    #[test]
    fn a_number_kept_as_text_is_a_number_and_an_empty_one_is_none() {
        let dir = temp("text");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            let id = session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
            c.execute_batch(&format!(
                "UPDATE session_history SET grandparent_rating_key = '' WHERE id = {id};
                 UPDATE session_history_metadata SET media_index = '', parent_media_index = '', year = '2008' WHERE id = {id};
                 UPDATE session_history_media_info SET width = '1920', height = '', bitrate = ' 8000 ', transcode_width = '' WHERE id = {id};"
            ))
            .unwrap();
        }
        let db = finstats(&dir);
        assert_eq!(run(&db, &path, &[wire(101, "ja")], None).unwrap().plays_imported, 1);
        let (item, width, height, bitrate): (String, Option<i64>, Option<i64>, Option<i64>) =
            db.conn().unwrap().query_row("SELECT item_id, width, height, bitrate FROM playbacks", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
        assert_eq!((item.as_str(), width, height, bitrate), ("1:film1", Some(1920), None, Some(8_000_000)), "the year in text still finds the film");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Each column read lands in the field that is its own: every one given a value no other has, and the session read
    /// back whole. The columns are read by name ([`Col`]); by where they stood in the row, one added in the middle moved
    /// every later field to its neighbour's value without a word from the compiler.
    #[test]
    fn every_column_is_read_into_its_own_field() {
        let dir = temp("columns");
        let path = backup(&dir);
        let c = Connection::open(&path).unwrap();
        let id = session(&c, 0, 101, "episode", 1, "Pilot", Some(("Low Orbit", 2, 1, 1)), Some(2021), 1000, 1600, 0, 600_000, 600_000, "transcode");
        c.execute_batch(&format!(
            "UPDATE session_history SET started = 11, stopped = 12, paused_counter = 13, rating_key = 14, grandparent_rating_key = 15, view_offset = 16,
                 ip_address = 'ip', player = 'player', product = 'product', product_version = 'version', machine_id = 'machine' WHERE id = {id};
             UPDATE session_history_metadata SET title = 'title', grandparent_title = 'show', parent_media_index = 17, media_index = 18, year = 19, duration = 20, live = 1 WHERE id = {id};
             UPDATE session_history_media_info SET transcode_decision = 'decision', container = 'container', bitrate = 21, video_codec = 'video', width = 22, height = 23,
                 video_dynamic_range = 'range', video_bit_depth = 24, audio_codec = 'audio', audio_channels = 25, audio_language_code = 'language',
                 subtitle_codec = 'subtitle', subtitle_language = 'subtitle language', transcode_container = 't container', transcode_video_codec = 't video',
                 transcode_audio_codec = 't audio', transcode_audio_channels = 26, transcode_width = 27, transcode_height = 28, transcode_hw_encode_title = 'hw',
                 stream_video_decision = 'video decision', stream_audio_decision = 'audio decision', stream_bitrate = 29 WHERE id = {id};"
        ))
        .unwrap();
        let read = c.prepare(&sessions_sql(&c).unwrap()).unwrap().query_row(["[101]"], session_of).unwrap();
        assert_eq!(
            serde_json::to_value(&read).unwrap(),
            json!({
                "id": id, "reference_id": id, "started": 11, "stopped": 12, "paused": 13, "user_id": 101, "media_type": "episode", "rating_key": 14, "show_key": 15,
                "view_offset_ms": 16, "ip": "ip", "player": "player", "product": "product", "product_version": "version", "machine_id": "machine",
                "title": "title", "show": "show", "season": 17, "episode": 18, "year": 19, "duration_ms": 20, "live": true, "decision": "decision", "container": "container",
                "streams": { "bitrate": 21_000, "video_codec": "video", "width": 22, "height": 23, "video_range": "range", "bit_depth": 24, "audio_codec": "audio",
                    "audio_channels": 25, "audio_language": "language", "subtitle_codec": "subtitle", "subtitle_language": "subtitle language" },
                "transcode": { "container": "t container", "video_codec": "t video", "audio_codec": "t audio", "audio_channels": 26, "width": 27, "height": 28, "hw": "hw",
                    "video_decision": "video decision", "audio_decision": "audio decision", "bitrate": 29_000 },
            })
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Every number in the file is somebody else's: a season or episode number Jellyfin could not keep is none, and a
    /// time, a pause or a bitrate past what an `i64` holds is never added up into a wrap or a panic.
    #[test]
    fn numbers_no_server_could_have_are_read_without_overflowing() {
        let dir = temp("overflow");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            let first = session(&c, 0, 101, "episode", 11, "Pilot", Some(("Low Orbit", 50, 1, 1)), Some(2021), 1000, 1600, 0, 600_000, 1_800_000, "transcode");
            let other = session(&c, 0, 101, "episode", 12, "Second", Some(("Low Orbit", 50, 1, 2)), Some(2021), 3000, 3600, 0, 600_000, 1_800_000, "transcode");
            let second = session(&c, other, 101, "episode", 12, "Second", Some(("Low Orbit", 50, 1, 2)), Some(2021), 4000, 4100, 0, 600_000, 1_800_000, "transcode");
            c.execute_batch(&format!(
                "UPDATE session_history_metadata SET media_index = {min}, parent_media_index = {big} WHERE id = {first};
                 UPDATE session_history SET started = {min}, stopped = {max}, paused_counter = {max} WHERE id = {second};
                 UPDATE session_history_media_info SET bitrate = {max}, stream_bitrate = {max} WHERE id = {first};",
                min = i64::MIN, max = i64::MAX, big = 1i64 << 40
            ))
            .unwrap();
        }
        let db = finstats(&dir);
        run(&db, &path, &[wire(101, "ja")], None).unwrap();
        let plays: Vec<(Option<i64>, Option<i64>)> =
            db.conn().unwrap().prepare("SELECT season_number, episode_number FROM playbacks").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(plays, [(None, None)], "the viewing from before any server ran is not imported, and the other has no numbers");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// As with a Jellystat file (`import::tests`): what is worked out after the commit may fail, and the import is in. So
    /// is the owner's word on the viewings somebody else has too: they are in the trash, and it says how many.
    #[test]
    fn an_import_that_is_committed_is_not_said_to_have_failed() {
        let dir = temp("committed");
        let path = backup(&dir);
        session(&Connection::open(&path).unwrap(), 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
        let db = finstats(&dir);
        run(&db, &path, &[wire(101, "jb")], None).unwrap();
        crate::db::regrouping_fails(&db.conn().unwrap());
        let res = run(&db, &path, &[wire(101, "ja")], None).expect("a committed import was said to have failed");
        assert_eq!((res.plays_imported, res.misplaced), (1, 1));
        let mut c = db.conn().unwrap();
        assert_eq!(settle_misplaced(&mut c, true, 5_000, 60).expect("viewings moved to the trash were said not to have been"), 1);
        assert_eq!(c.query_row("SELECT deleted_at FROM playbacks WHERE user_id = '1:jb'", [], |r| r.get::<_, Option<i64>>(0)).unwrap(), Some(5_000));
        drop(c);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_same_backup_twice_is_once() {
        let dir = temp("twice");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
        }
        let db = finstats(&dir);
        assert_eq!(run(&db, &path, &[wire(101, "ja")], None).unwrap().plays_imported, 1);
        let again = run(&db, &path, &[wire(101, "ja")], None).unwrap();
        assert_eq!((again.plays_imported, again.plays_skipped), (0, 1));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// What each play is of, and when and how long it ran, in the order they were stored.
    fn times(db: &Db) -> Vec<(String, i64, i64, i64)> {
        db.conn().unwrap().prepare("SELECT item_name, started_at, ended_at, duration_s FROM playbacks ORDER BY id").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect()
    }

    /// A viewing Tautulli kept no real time for is not one the history already has.
    #[test]
    fn a_viewing_from_no_time_a_server_ran_is_unreadable_not_already_here() {
        let dir = temp("no-time");
        let path = backup(&dir);
        {
            let c = Connection::open(&path).unwrap();
            session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
            let id = session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 9000, 9600, 0, 600_000, 600_000, "direct play");
            c.execute("UPDATE session_history SET started = 0, stopped = 0 WHERE id = ?1", [id]).unwrap();
        }
        let res = run(&finstats(&dir), &path, &[wire(101, "ja")], None).unwrap();
        assert_eq!((res.plays_imported, res.plays_skipped, res.unreadable_rows), (1, 0, 1));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A play under a stand-in id is only known to be one already here once it has been attached to its title, after it was
    /// written: it was said to have come in, at every import of the file. What was taken out again was already here.
    #[test]
    fn plays_found_to_be_here_already_once_attached_are_counted_as_such() {
        let dir = temp("count");
        let path = backup(&dir);
        let db = finstats(&dir);
        {
            let (c, f) = (Connection::open(&path).unwrap(), db.conn().unwrap());
            for n in 0..5 {
                let start = 100_000 * n;
                session(&c, 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), start, start + 600, 0, 600_000, 600_000, "direct play");
                f.execute("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES ('jellystat', '1:ja', 'alice', '1:film1', 'Big Buck Bunny', 'Movie', ?1, ?1 + 600, 600)", [T0 + start]).unwrap();
            }
            session(&c, 0, 101, "movie", 2, "Sintel", None, Some(2010), 900_000, 900_600, 0, 600_000, 600_000, "direct play");
        }
        let res = run(&db, &path, &[wire(101, "ja")], None).unwrap();
        assert_eq!((res.plays_imported, res.plays_skipped), (1, 5));
        let again = run(&db, &path, &[wire(101, "ja")], None).unwrap();
        assert_eq!((again.plays_imported, again.plays_skipped), (0, 6));
        assert_eq!(times(&db).len(), 6);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A history row's id is a plain counter, so a second Tautulli, or one installed again, counts its own from 1: its
    /// plays are other plays, whatever their ids. Only the same person's same start under that id is the play already here.
    #[test]
    fn another_tautulli_s_plays_are_not_the_first_one_s_for_having_their_ids() {
        let (one, two) = (temp("ids-one"), temp("ids-two"));
        let (first, second) = (backup(&one), backup(&two));
        session(&Connection::open(&first).unwrap(), 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
        session(&Connection::open(&second).unwrap(), 0, 101, "movie", 70, "Sintel", None, Some(2010), 90_000, 90_600, 0, 600_000, 600_000, "direct play");
        let db = finstats(&one);
        assert_eq!(run(&db, &first, &[wire(101, "ja")], None).unwrap().plays_imported, 1);
        let before = times(&db);
        assert_eq!(run(&db, &second, &[wire(101, "ja")], None).unwrap().plays_imported, 1, "the same id at another start");
        assert_eq!(times(&db)[0], before[0], "the play already here is left as it was");
        // Each file again, in either order, adds nothing.
        for file in [&second, &first, &second] {
            let again = run(&db, file, &[wire(101, "ja")], None).unwrap();
            assert_eq!((again.plays_imported, again.plays_skipped), (0, 1));
        }
        // Nor does it once the play that had the plain id is gone and the id is free again.
        db.conn().unwrap().execute("DELETE FROM playbacks WHERE source_id = 'tautulli:1'", []).unwrap();
        assert_eq!(run(&db, &second, &[wire(101, "ja")], None).unwrap().plays_imported, 0);
        let _ = std::fs::remove_dir_all(one);
        let _ = std::fs::remove_dir_all(two);
    }

    /// Wired to the wrong person and then to the right one: the right one gets the play. What was written for the first
    /// stays until the owner says it goes, and can be brought back from the trash.
    #[test]
    fn a_corrected_wire_brings_the_play_to_the_person_it_now_names() {
        let dir = temp("rewired");
        let path = backup(&dir);
        session(&Connection::open(&path).unwrap(), 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1600, 0, 600_000, 600_000, "direct play");
        let db = finstats(&dir);
        run(&db, &path, &[wire(101, "jb")], None).unwrap();
        for imported in [1, 0] {
            let res = run(&db, &path, &[wire(101, "ja")], None).unwrap();
            assert_eq!((res.plays_imported, res.misplaced), (imported, 1), "the first copy is found each time");
        }
        let mut whose: Vec<String> = plays(&db).into_iter().map(|p| p.0).collect();
        whose.sort();
        assert_eq!(whose, ["1:ja", "1:jb"], "and nothing moves it but the owner");
        // Moved on their word: the wrong person's copy alone, into the trash.
        let mut c = db.conn().unwrap();
        assert_eq!(misplaced(&c).unwrap(), 1);
        assert_eq!(settle_misplaced(&mut c, true, 5_000, 60).unwrap(), 1);
        let left: Vec<(String, Option<i64>)> = c.prepare("SELECT user_id, deleted_at FROM playbacks ORDER BY user_id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(left, [("1:ja".to_string(), None), ("1:jb".to_string(), Some(5_000))]);
        assert_eq!((misplaced(&c).unwrap(), settle_misplaced(&mut c, true, 6_000, 60).unwrap()), (0, 0), "once");
        drop(c);
        // Wired back: now alice's is the wrong one. Left alone on the owner's word, it is not asked about again until the next import.
        let res = run(&db, &path, &[wire(101, "jb")], None).unwrap();
        assert_eq!(res.misplaced, 1);
        let mut c = db.conn().unwrap();
        assert_eq!(settle_misplaced(&mut c, false, 7_000, 60).unwrap(), 0);
        assert_eq!(misplaced(&c).unwrap(), 0);
        assert_eq!(c.query_row("SELECT deleted_at FROM playbacks WHERE user_id = '1:ja'", [], |r| r.get::<_, Option<i64>>(0)).unwrap(), None);
        drop(c);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A newer backup in which a viewing already here was resumed: it is the same viewing, longer. The time since is added
    /// to Tautulli's own row, never taken from it, and not where something else recorded what came after.
    #[test]
    fn a_viewing_resumed_since_the_last_import_gets_the_time_since() {
        let dir = temp("resumed-since");
        let path = backup(&dir);
        let first = session(&Connection::open(&path).unwrap(), 0, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 1000, 1300, 0, 300_000, 600_000, "direct play");
        let db = finstats(&dir);
        run(&db, &path, &[wire(101, "ja")], None).unwrap();
        let old = std::fs::read(&path).unwrap();
        session(&Connection::open(&path).unwrap(), first, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 90_000, 90_300, 0, 600_000, 600_000, "direct play");
        // FinStats was running by then and has the second half itself: added to the row as well, it would count twice.
        db.conn().unwrap().execute_batch("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES ('live', '1:ja', 'alice', '1:film1', 'Big Buck Bunny', 'Movie', 1790090005, 1790090295, 290)").unwrap();
        let kept = run(&db, &path, &[wire(101, "ja")], None).unwrap();
        assert_eq!((kept.plays_imported, kept.plays_skipped, kept.plays_extended), (0, 1, 0));
        db.conn().unwrap().execute("DELETE FROM playbacks WHERE source = 'live'", []).unwrap();
        for extended in [1, 0] {
            let again = run(&db, &path, &[wire(101, "ja")], None).unwrap();
            assert_eq!((again.plays_imported, again.plays_skipped, again.plays_extended), (0, 1 - extended, extended));
            assert_eq!(times(&db), [("Big Buck Bunny".to_string(), 1_790_001_000, 1_790_090_300, 600)]);
        }
        // The older backup again: nothing is taken back.
        std::fs::write(&path, old).unwrap();
        assert_eq!(run(&db, &path, &[wire(101, "ja")], None).unwrap().plays_extended, 0);
        assert_eq!(times(&db), [("Big Buck Bunny".to_string(), 1_790_001_000, 1_790_090_300, 600)]);
        // Nor is one in the trash woken.
        db.conn().unwrap().execute("UPDATE playbacks SET deleted_at = 1, ended_at = 1790001300, duration_s = 300", []).unwrap();
        session(&Connection::open(&path).unwrap(), first, 101, "movie", 1, "Big Buck Bunny", None, Some(2008), 90_000, 90_300, 0, 600_000, 600_000, "direct play");
        assert_eq!(run(&db, &path, &[wire(101, "ja")], None).unwrap().plays_extended, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_that_is_not_a_tautulli_backup_is_refused_and_changes_nothing() {
        let dir = temp("foreign");
        let other = dir.join("other.db");
        Connection::open(&other).unwrap().execute_batch("CREATE TABLE notes (id INTEGER, text TEXT)").unwrap();
        assert!(format!("{:#}", open(&other).unwrap_err()).contains("Tautulli"));
        let garbage = dir.join("garbage.db");
        std::fs::write(&garbage, b"name,watched\nalice,Big Buck Bunny\n").unwrap();
        assert!(format!("{:#}", open(&garbage).unwrap_err()).contains("Tautulli"));
        let db = finstats(&dir);
        assert!(run(&db, &garbage, &[wire(101, "ja")], None).is_err());
        assert!(plays(&db).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_zipped_backup_is_unpacked_and_a_plain_one_is_left_as_it_is() {
        use std::io::Write;
        let dir = temp("zip");
        let plain = backup(&dir);
        let bytes = std::fs::read(&plain).unwrap();
        // Stored, as some tools write it, and deflated, as Tautulli's download does.
        let stored = dir.join("stored.db.zip");
        std::fs::write(&stored, crate::card::zip(&[("tautulli.db".into(), bytes.clone())])).unwrap();
        let deflated = dir.join("deflated.db.zip");
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&bytes).unwrap();
        std::fs::write(&deflated, zip_deflated("tautulli.db", &bytes, &enc.finish().unwrap())).unwrap();
        for path in [&stored, &deflated, &plain] {
            unpack(path).unwrap();
            assert_eq!(std::fs::read(path).unwrap(), bytes, "{}", path.display());
            assert!(open(path).is_ok());
        }
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&deflated).unwrap().permissions().mode() & 0o077, 0, "what was unpacked may be read by anybody");
        let not_a_db = dir.join("readme.zip");
        std::fs::write(&not_a_db, crate::card::zip(&[("readme.txt".into(), b"hello".to_vec())])).unwrap();
        assert!(format!("{:#}", unpack(&not_a_db).unwrap_err()).contains("Tautulli"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An entry is written out no further than the size its directory claims (and one byte to see it lied): fifty kilobytes
    /// of deflated zeros inflate into fifty megabytes, and a few megabytes into everything the disk has.
    #[test]
    fn a_zip_entry_is_never_written_past_the_size_it_claims() {
        use std::io::Write;
        struct Count(u64);
        impl Write for Count {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0 += b.len() as u64;
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        enc.write_all(&vec![0u8; 50 << 20]).unwrap();
        let bomb = enc.finish().unwrap();
        for (method, packed) in [(8, &bomb[..]), (0, &[0u8; 4096][..])] {
            let mut out = Count(0);
            assert_eq!(inflate(method, packed, 10, &mut out).unwrap().unwrap(), 11, "method {method}");
            assert_eq!(out.0, 11);
        }
        assert!(inflate(12, &bomb[..], 10, &mut Count(0)).is_none(), "a method nobody reads");
    }

    /// A backup written in WAL mode is read without SQLite leaving its journal beside it: the `-wal` and `-shm` files
    /// stayed in the data folder for good. Whatever an older version left is swept with the upload.
    #[test]
    fn a_backup_in_wal_mode_is_read_without_leaving_a_journal_behind() {
        let dir = temp("wal");
        let path = backup(&dir);
        Connection::open(&path).unwrap().execute_batch("PRAGMA journal_mode = WAL;").unwrap();
        let held = dir.join(UPLOAD);
        std::fs::rename(&path, &held).unwrap();
        plex_users(&open(&held).unwrap()).unwrap();
        let names = |dir: &Path| { let mut n: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect(); n.sort(); n };
        assert_eq!(names(&dir), [UPLOAD], "reading it left a journal beside it");
        for left in ["tautulli-upload.db-wal", "tautulli-upload.db-shm", "tautulli-upload.3.part-wal", "tautulli-upload.3.part-shm"] {
            std::fs::write(dir.join(left), b"x").unwrap();
        }
        assert!(sweep(&dir, std::time::Duration::ZERO));
        assert!(names(&dir).is_empty(), "{:?}", names(&dir));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_upload_left_waiting_is_swept_away_and_nothing_else_is() {
        let dir = temp("sweep");
        for name in [UPLOAD, "tautulli-upload.part", "tautulli-upload.unpacking", "tautulli-upload.7.part", "tautulli-upload.7.unpacking", "tautulli-upload.db.rows", "finstats.db", "jellystat-upload.tmp"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        assert!(!sweep(&dir, std::time::Duration::from_secs(3600)), "younger than the limit: kept");
        assert!(dir.join(UPLOAD).exists());
        assert!(sweep(&dir, std::time::Duration::ZERO), "at start-up, whatever its age");
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["finstats.db", "jellystat-upload.tmp"], "only what a Tautulli upload leaves");
        assert!(!sweep(&dir, std::time::Duration::ZERO), "nothing left to sweep");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A one-entry zip whose entry is deflated (method 8), as a zip tool writes it.
    fn zip_deflated(name: &str, raw: &[u8], packed: &[u8]) -> Vec<u8> {
        let crc = {
            let mut h = flate2::Crc::new();
            h.update(raw);
            h.sum()
        };
        let mut out = vec![];
        let local = |out: &mut Vec<u8>| {
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&[20, 0, 0, 0, 8, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
        };
        local(&mut out);
        out.extend_from_slice(packed);
        let central_at = out.len() as u32;
        out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        out.extend_from_slice(&[20, 0, 20, 0, 0, 0, 8, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&[0; 12]);
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        let central_len = out.len() as u32 - central_at;
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]);
        out.extend_from_slice(&central_len.to_le_bytes());
        out.extend_from_slice(&central_at.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }
}
