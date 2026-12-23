//! Servers, and the 2.5.0 update that files everything an install holds under the first one ("Servers" in
//! DECISIONS.md).
//!
//! `servers` has a row for each Jellyfin FinStats follows; its number is what stands in front of every id of that
//! server (`ids.rs`). Until a second can be added there is one row, number 1, made by migration 47.
//!
//! The update: every id written before 2.5.0 has no server, and all of them were the first server's. `file_under`
//! gives them it, once, in the migration's own transaction, so a database is either wholly as 2.4 left it or wholly
//! as 2.5 wants it. The plain id columns are listed in `ID_COLUMNS` and rewritten in SQL; the strings an id is only a
//! part of (an import's own id for a play, an alert's key, a finding's key, an audit entry's target) each have their
//! rule here, in Rust, because a backup from before 2.5.0 needs the very same rules when it is restored (`backup.rs`).

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::db::rusqlite::{Connection, params};
use crate::ids;

/// Every column that holds one id of a server and nothing else, by table. The update rewrites exactly these, a backup
/// from before 2.5.0 gets its server in exactly these, and a test holds the list to the schema: a text column is here,
/// in `PARTS`, or in the test's own list of what holds no id.
pub const ID_COLUMNS: &[(&str, &[&str])] = &[
    ("sessions", &["user_id"]),
    ("users", &["id"]),
    ("libraries", &["id"]),
    ("items", &["id", "library_id", "series_id", "season_id"]),
    ("item_people", &["item_id", "person_id"]),
    ("item_external", &["item_id"]),
    ("user_items", &["user_id", "item_id"]),
    ("visible_items", &["user_id", "item_id"]),
    ("playbacks", &["user_id", "item_id", "series_id", "season_id", "library_id"]),
    ("devices", &["user_id"]),
    ("server_events", &["user_id", "item_id"]),
    ("manual_seen", &["user_id", "item_id"]),
    ("located", &["from_id", "to_id", "by"]),
    ("api_keys", &["user_id"]),
    ("key_templates", &["user_id"]),
    ("user_permissions", &["user_id"]),
    ("public_profiles", &["user_id"]),
    ("appearance", &["user_id"]),
    ("welcomed", &["user_id"]),
    ("watchlist", &["user_id", "item_id"]),
    ("audit", &["user_id"]),
    ("requests", &["jellyfin_user_id", "jellyfin_media_id", "user_id", "item_id"]),
    ("upcoming", &["item_id"]),
    ("notify_targets", &["owner_id"]),
    ("notify_events", &["user_id"]),
    ("security_alerts", &["user_id"]),
    ("health_findings", &["item_id"]),
    ("health_libraries", &["library_id"]),
    // Made after the update (48, the recommendations): born with their servers, and passed over by it.
    ("collections", &["id"]),
    ("collection_items", &["collection_id", "item_id"]),
    ("rec_feedback", &["user_id", "item_id"]),
    ("rec_blocks", &["user_id"]),
    ("rec_preferences", &["user_id"]),
    ("rec_settings", &["user_id"]),
    ("rec_scores", &["user_id", "item_id"]),
    ("rec_title_features", &["item_id"]),
    ("rec_copies", &["copy_id", "item_id"]),
    ("rec_impressions", &["user_id", "item_id"]),
    ("rec_opened", &["user_id", "item_id"]),
];

/// Every column an id is only a part of: each has its rule below, applied by `parts_of_the_library`,
/// `parts_about_people` and the plays' own SQL. Listed for the test that holds the schema to these lists.
#[cfg(test)]
pub const PARTS: &[(&str, &str)] = &[
    ("playbacks", "source_id"),
    ("users", "access_libraries"),
    ("security_alerts", "dedupe"),
    ("notify_events", "dedupe"),
    ("notify_events", "link"),
    ("health_findings", "key"),
    ("health_findings", "evidence"),
    ("health_libraries", "key"),
    ("health_dismissed", "key"),
    ("audit", "target"),
    ("audit", "detail"),
    // A feature or a target names a person or a title by id (`actor:1:c41d…`, `title:1:c41d…`). Made after the update
    // and in no backup from before it, so no rule is needed: they are written with their servers.
    ("rec_blocks", "target"),
    ("rec_preferences", "feature"),
    ("rec_title_features", "feature"),
    ("rec_features", "feature"),
    ("rec_scores", "because"),
];

/// The plain id columns of one table.
pub fn id_columns(table: &str) -> &'static [&'static str] {
    ID_COLUMNS.iter().find(|(t, _)| *t == table).map_or(&[], |(_, cols)| cols)
}

// ---------------------------------------------------------------- what a server is called

/// What a server is called and the version it runs: the owner's own name for it when they gave it one, else Jellyfin's.
/// `None` when FinStats follows no such server.
pub fn named(conn: &Connection, server: i64) -> Result<Option<(String, String)>> {
    use crate::db::rusqlite::OptionalExtension;
    Ok(conn.query_row("SELECT COALESCE(NULLIF(TRIM(custom_name), ''), name), COALESCE(version, '') FROM servers WHERE id = ?1", [server], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}

/// What a server said of itself, kept: its name, its version and the id it gives itself. What it did not say stays as
/// it was; the owner's own name for it is theirs and is never written over.
pub fn heard(conn: &Connection, server: i64, name: Option<&str>, version: Option<&str>, jellyfin_id: Option<&str>) -> Result<()> {
    let said = |v: Option<&str>| v.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    conn.execute(
        "UPDATE servers SET name = COALESCE(?2, name), version = COALESCE(?3, version), jellyfin_id = COALESCE(?4, jellyfin_id) WHERE id = ?1",
        params![server, said(name), said(version), said(jellyfin_id).map(|id| ids::plain(&id))],
    )?;
    Ok(())
}

// ---------------------------------------------------------------- the rules for an id inside a longer string

/// A play's import id (`playbacks.source_id`). Two shapes hold a user's id: a restored play's
/// (`restored:<user>:<start>:<end>`, `playback::restored_id`) and a Tautulli play's second form
/// (`tautulli:<row>:<user>:<start>`). Jellystat's and Streamystats' are the tracker's own row ids.
pub fn source_id(server: i64, id: &str) -> String {
    for prefix in ["restored:", "tautulli:"] {
        let Some(rest) = id.strip_prefix(prefix) else { continue };
        // A restored play's user comes first; a Tautulli play's after its row number.
        let (head, user_on) = if prefix == "restored:" { ("", rest) } else { rest.split_once(':').map_or((rest, ""), |(row, tail)| (&rest[..=row.len()], tail)) };
        if user_on.is_empty() || user_on.starts_with(':') {
            return id.to_string();
        }
        let (user, tail) = split_id(user_on);
        return format!("{prefix}{head}{}{tail}", ids::stored(server, user));
    }
    id.to_string()
}

/// The id a string begins with, and what follows it. An id that already names its server is taken with it, a
/// stand-in (`plex:12`, `plex:12:0f3a…`) cannot be told from what follows and is not expected here: these strings are
/// about people and library titles.
fn split_id(s: &str) -> (&str, &str) {
    let from = if ids::server_of(s).is_some() { s.find(':').map_or(0, |i| i + 1) } else { 0 };
    match s[from..].find(':') {
        Some(end) => s.split_at(from + end),
        None => (s, ""),
    }
}

/// A security alert's key (`security_alerts.dedupe`): `travel:<user>:<sighting>` or `country:<user>:<code>`.
pub fn alert_key(server: i64, key: &str) -> String {
    for kind in ["travel:", "country:"] {
        if let Some(rest) = key.strip_prefix(kind).filter(|r| !r.is_empty() && !r.starts_with(':')) {
            let (user, tail) = split_id(rest);
            return format!("{kind}{}{tail}", ids::stored(server, user));
        }
    }
    key.to_string()
}

/// A notification's key (`notify_events.dedupe`), where it holds an id: an alert's key behind `notify:`, new titles
/// (`notify:new_items:<title>:<day>`), a recap that is ready (`notify:recap:<year>:<user>`) and a watchlist title that
/// arrived (`notify:watchlist:<user>:<title>`). Every other key holds numbers and names.
pub fn event_key(server: i64, key: &str) -> String {
    let Some(rest) = key.strip_prefix("notify:") else { return key.to_string() };
    let own = |id: &str| ids::stored(server, id);
    if rest.starts_with("travel:") || rest.starts_with("country:") {
        return format!("notify:{}", alert_key(server, rest));
    }
    if let Some(rest) = rest.strip_prefix("new_items:") {
        // The day is the last part; a title's id may itself hold colons (a stand-in never arrives, but a name could).
        return match rest.rsplit_once(':') {
            Some((id, day)) if !id.is_empty() => format!("notify:new_items:{}:{day}", own(id)),
            _ => key.to_string(),
        };
    }
    if let Some(rest) = rest.strip_prefix("recap:") {
        return match rest.split_once(':') {
            Some((year, user)) if !user.is_empty() => format!("notify:recap:{year}:{}", own(user)),
            _ => key.to_string(),
        };
    }
    if let Some(rest) = rest.strip_prefix("watchlist:") {
        let (user, item) = split_id(rest);
        return match item.strip_prefix(':') {
            Some(item) if !user.is_empty() && !item.is_empty() => format!("notify:watchlist:{}:{}", own(user), own(item)),
            _ => key.to_string(),
        };
    }
    key.to_string()
}

/// A notification's link (`notify_events.link`): `/items/<title>` is the one with an id in it.
pub fn event_link(server: i64, link: &str) -> String {
    match link.strip_prefix("/items/") {
        Some(id) if !id.is_empty() => format!("/items/{}", ids::stored(server, id)),
        _ => link.to_string(),
    }
}

/// The kinds of Library health finding. Each one's key is `<kind>:<title>` with, for some, a season or a language
/// behind it. Capacity's findings (`capacity:…`) are about the server and hold no id.
const FINDING_KINDS: [&str; 8] = ["gap", "episode_drift", "season_drift", "thin", "dub", "unidentified", "copies", "versions"];

/// A finding's key (`health_findings.key`, `health_libraries.key`, `health_dismissed.key`, and an audit entry about a
/// finding).
pub fn finding_key(server: i64, key: &str) -> String {
    match key.split_once(':') {
        Some((kind, rest)) if FINDING_KINDS.contains(&kind) && !rest.is_empty() => {
            let (id, tail) = split_id(rest);
            format!("{kind}:{}{tail}", ids::stored(server, id))
        }
        _ => key.to_string(),
    }
}

/// A finding's evidence (`health_findings.evidence`): the files and episodes it lists say which title and library.
pub fn evidence(server: i64, json: &str) -> String {
    fn files(server: i64, list: Option<&mut Value>) {
        for f in list.and_then(Value::as_array_mut).into_iter().flatten() {
            for key in ["id", "library_id"] {
                if let Some(id) = f.get(key).and_then(Value::as_str) {
                    f[key] = ids::stored(server, id).into();
                }
            }
        }
    }
    let Ok(mut v) = serde_json::from_str::<Value>(json) else { return json.to_string() };
    if !v.is_object() {
        return json.to_string();
    }
    files(server, v.get_mut("episodes"));
    files(server, v.get_mut("files"));
    for example in v.get_mut("examples").and_then(Value::as_array_mut).into_iter().flatten() {
        files(server, example.get_mut("files"));
    }
    v.to_string()
}

/// The libraries Jellyfin opens to somebody (`users.access_libraries`): a list of their ids.
pub fn library_list(server: i64, json: &str) -> String {
    match serde_json::from_str::<Vec<String>>(json) {
        Ok(list) => serde_json::to_string(&list.iter().map(|id| ids::stored(server, id)).collect::<Vec<_>>()).unwrap_or_else(|_| json.to_string()),
        Err(_) => json.to_string(),
    }
}

/// The audit entries whose target is a person.
const ABOUT_A_PERSON: [&str; 7] = ["appearance_changed", "welcomed", "profile_published", "profile_changed", "profile_unpublished", "profile_link_reset", "permissions_changed"];
/// Every kind of entry `audit_entry` changes something of.
const AUDIT_KINDS: [&str; 11] = [
    "appearance_changed", "welcomed", "profile_published", "profile_changed", "profile_unpublished", "profile_link_reset", "permissions_changed",
    "title_located", "finding_dismissed", "finding_undismissed", "key_revoked",
];

/// An audit entry's target and detail, by its kind: a person, a title that was pointed at another (and the other, in
/// the detail), a finding's key, and whose key was revoked. Every other target is a number, a file or a word.
pub fn audit_entry(server: i64, kind: &str, target: Option<&str>, detail: &str) -> (Option<String>, String) {
    let own = |id: &str| ids::stored(server, id);
    let in_detail = |key: &str| -> String {
        match serde_json::from_str::<Value>(detail) {
            Ok(mut v) if v.get(key).and_then(Value::as_str).is_some_and(|id| !id.is_empty()) => {
                v[key] = own(v[key].as_str().unwrap_or_default()).into();
                v.to_string()
            }
            _ => detail.to_string(),
        }
    };
    let same = || (target.map(str::to_string), detail.to_string());
    match kind {
        // "defaults" is the permissions everybody gets, not a person.
        k if ABOUT_A_PERSON.contains(&k) => (target.map(|t| if t == "defaults" { t.to_string() } else { own(t) }), detail.to_string()),
        "title_located" => (target.map(own), in_detail("to")),
        "finding_dismissed" | "finding_undismissed" => (target.map(|t| finding_key(server, t)), detail.to_string()),
        "key_revoked" => (target.map(str::to_string), in_detail("owner_id")),
        _ => same(),
    }
}

/// The first id column of a backup's row (`{"t": table, "r": {column: value}}`) that holds an id which is not
/// `server`'s: one with no server, or with another. A file that says its ids carry their server is held to it with
/// this, a row at a time.
pub fn not_of(server: i64, line: &Value) -> Option<&'static str> {
    let table = line.get("t").and_then(Value::as_str)?;
    let row = line.get("r").and_then(Value::as_object)?;
    id_columns(table).iter().copied().find(|column| row.get(*column).and_then(Value::as_str).is_some_and(|id| !id.is_empty() && ids::server_of(id) != Some(server)))
}

/// A rule that gives the id inside a longer string its server.
type Rule = fn(i64, &str) -> String;

/// One row of a backup written before ids carried their server (`{"t": table, "r": {column: value}}`), given `server`:
/// its plain id columns, and the ids inside the strings the rules above know. The same rewrite the update makes of the
/// table itself, a row at a time, so what a restore brings meets what an update left.
pub fn file_row(server: i64, line: &mut Value) {
    let Some(table) = line.get("t").and_then(Value::as_str).map(str::to_string) else { return };
    let Some(row) = line.get_mut("r").and_then(Value::as_object_mut) else { return };
    for column in id_columns(&table) {
        if let Some(id) = row.get(*column).and_then(Value::as_str) {
            row.insert((*column).to_string(), ids::stored(server, id).into());
        }
    }
    let rule: Option<(&str, Rule)> = match table.as_str() {
        "playbacks" => Some(("source_id", source_id)),
        "security_alerts" => Some(("dedupe", alert_key)),
        "health_dismissed" => Some(("key", finding_key)),
        _ => None,
    };
    if let Some((column, rule)) = rule
        && let Some(was) = row.get(column).and_then(Value::as_str)
    {
        row.insert(column.to_string(), rule(server, was).into());
    }
    if table == "audit" {
        let kind = row.get("kind").and_then(Value::as_str).unwrap_or_default().to_string();
        // A row's detail is the JSON as text, as the table keeps it.
        let detail = row.get("detail").map(|d| d.as_str().map_or_else(|| d.to_string(), str::to_string));
        let (target, detail) = audit_entry(server, &kind, row.get("target").and_then(Value::as_str), detail.as_deref().unwrap_or("{}"));
        if let Some(target) = target {
            row.insert("target".into(), target.into());
        }
        if row.contains_key("detail") {
            row.insert("detail".into(), detail.into());
        }
    }
}

// ---------------------------------------------------------------- the update

/// The parts of the update, in the order they run. The first is `db.rs`'s own (the copy taken before anything is
/// changed); the rest are `file_under`'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Copy,
    Server,
    Plays,
    Library,
    Accounts,
    Indexes,
    Check,
}

impl Step {
    pub const ALL: [Step; 7] = [Step::Copy, Step::Server, Step::Plays, Step::Library, Step::Accounts, Step::Indexes, Step::Check];
    pub fn key(self) -> &'static str {
        match self {
            Step::Copy => "copy",
            Step::Server => "server",
            Step::Plays => "plays",
            Step::Library => "library",
            Step::Accounts => "accounts",
            Step::Indexes => "indexes",
            Step::Check => "check",
        }
    }
}

/// Told where the update is: the step, how much of it is done and of how much (0 of 0 when it has no count).
pub type Report<'a> = &'a (dyn Fn(Step, u64, u64) + Sync);

/// A report nobody reads.
#[cfg(test)]
pub fn silent(_: Step, _: u64, _: u64) {}

/// The indexes of `playbacks` over an id. A row's ids all change, so each of these would be rewritten row by row: a
/// million plays took 2 min 16 s that way and 41 s with them dropped first and built again afterwards, as written in
/// the migrations that made them.
const PLAY_INDEXES: [(&str, &str); 6] = [
    ("idx_pb_user", "CREATE INDEX idx_pb_user   ON playbacks(user_id, ended_at)"),
    ("idx_pb_item", "CREATE INDEX idx_pb_item   ON playbacks(item_id, ended_at)"),
    ("idx_pb_series", "CREATE INDEX idx_pb_series ON playbacks(series_id, ended_at)"),
    ("idx_pb_item_start", "CREATE INDEX idx_pb_item_start ON playbacks(item_id, started_at)"),
    ("idx_pb_user_item", "CREATE INDEX idx_pb_user_item ON playbacks(user_id, item_id, started_at)"),
    ("idx_pb_user_item_end", "CREATE INDEX idx_pb_user_item_end ON playbacks(user_id, item_id, ended_at)"),
];

/// Plays rewritten between two reports.
const PLAYS_AT_ONCE: i64 = 20_000;

/// The tables of the library, and the ones about people: which step's count a table's rows belong to.
const LIBRARY_TABLES: [&str; 9] = ["libraries", "items", "item_people", "item_external", "user_items", "visible_items", "upcoming", "health_findings", "health_libraries"];

/// `column` with `server` in front, in SQL: nothing stays nothing, and an empty text stays empty.
fn in_front(server: i64, column: &str) -> String {
    format!("{column} = CASE WHEN {column} = '' THEN {column} ELSE '{server}:' || {column} END")
}

/// `playbacks.source_id` in SQL, the same rule as `source_id` (a test holds the two together): the plays are too many
/// to be handed to Rust one by one.
fn source_id_sql(server: i64) -> String {
    let rest = "substr(source_id, 10)"; // both prefixes are nine characters
    format!(
        "source_id = CASE
            WHEN source_id GLOB 'restored:[^:]*' THEN 'restored:{server}:' || {rest}
            WHEN source_id GLOB 'tautulli:*:[^:]*' AND instr({rest}, ':') > 0 AND substr({rest}, instr({rest}, ':') + 1, 1) NOT IN ('', ':')
                 THEN 'tautulli:' || substr({rest}, 1, instr({rest}, ':')) || '{server}:' || substr({rest}, instr({rest}, ':') + 1)
            ELSE source_id END"
    )
}

/// Where the stretch of plays that begins at play ?1 ends, ?2 plays on.
const STRETCH_END: &str = "SELECT MAX(id) FROM (SELECT id FROM playbacks WHERE id >= ?1 ORDER BY id LIMIT ?2)";

/// The rewrite of one stretch of plays, from play ?1 to play ?2.
fn stretch_sql(set: &[String]) -> String {
    format!("UPDATE playbacks SET {} WHERE id >= ?1 AND id <= ?2", set.join(", "))
}

/// Give everything written before 2.5.0 its server: `server` in front of every id there is. Runs inside the
/// transaction of the migration that made `servers`, so it happens whole or not at all, and once.
pub fn file_under(tx: &Connection, server: i64, report: Report) -> Result<()> {
    // `notify_targets.owner_id` points at `users.id`, and both change: the pair is checked when the transaction ends.
    tx.execute_batch("PRAGMA defer_foreign_keys = ON")?;
    let count = |table: &str| -> Result<u64> { Ok(tx.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get::<_, i64>(0))? as u64) };
    report(Step::Server, 1, 1);

    // Plays.
    let plays = count("playbacks")?;
    report(Step::Plays, 0, plays);
    for (name, _) in PLAY_INDEXES {
        tx.execute_batch(&format!("DROP INDEX IF EXISTS {name}"))?;
    }
    // The ids alone, which no index left on the table covers: a walk of the table from end to end. The import id is in
    // a unique index, and naming it here made SQLite take every play's entry out of that index and put it back, in no
    // order at all: four million plays slowed from 40,000 a second to 15,000 as they went.
    let set: Vec<String> = id_columns("playbacks").iter().map(|c| in_front(server, c)).collect();
    // By the plays' own numbers, a stretch at a time, so there is something to report between two stretches.
    // Each stretch is asked for by where it begins and ends, both as plain bounds SQLite can go straight to: with
    // "nothing yet, or after this one" for its beginning, every stretch was found by walking the table from its first
    // play, and four million plays took five minutes where they take twenty seconds.
    let rewrite = stretch_sql(&set);
    let (mut from, mut done) = (i64::MIN, 0u64);
    loop {
        let upto: Option<i64> = tx.query_row(STRETCH_END, params![from, PLAYS_AT_ONCE], |r| r.get(0))?;
        let Some(upto) = upto else { break };
        done += tx.execute(&rewrite, params![from, upto])? as u64;
        report(Step::Plays, done, plays);
        let Some(next) = upto.checked_add(1) else { break };
        from = next;
    }
    // The few import ids that hold a user's id (a restored play's, a Tautulli play's second form), found by how they
    // begin, through that same index.
    tx.execute(&format!("UPDATE playbacks SET {} WHERE source_id GLOB 'restored:*' OR source_id GLOB 'tautulli:*:*'", source_id_sql(server)), [])?;

    // The library, then everything about people: every other plain id column, a table at a time.
    // A table made by a later migration (the recommendations') is not there yet: it is born with its servers.
    let mut others: Vec<&(&str, &[&str])> = vec![];
    for listed in ID_COLUMNS.iter().filter(|(t, _)| *t != "playbacks") {
        if exists(tx, listed.0)? {
            others.push(listed);
        }
    }
    for (step, library) in [(Step::Library, true), (Step::Accounts, false)] {
        let tables: Vec<&&(&str, &[&str])> = others.iter().filter(|(t, _)| LIBRARY_TABLES.contains(t) == library).collect();
        let mut rows = Vec::with_capacity(tables.len());
        for (table, _) in tables.iter().map(|t| **t) {
            rows.push(count(table)?);
        }
        let (total, mut done) = (rows.iter().sum::<u64>(), 0u64);
        report(step, 0, total);
        for ((table, columns), n) in tables.iter().map(|t| **t).zip(rows) {
            let set: Vec<String> = columns.iter().map(|c| in_front(server, c)).collect();
            tx.execute(&format!("UPDATE {table} SET {}", set.join(", ")), []).with_context(|| format!("giving the ids of {table} their server"))?;
            done += n;
            report(step, done, total);
        }
        if library {
            parts_of_the_library(tx, server)?;
        } else {
            parts_about_people(tx, server)?;
        }
    }

    report(Step::Indexes, 0, PLAY_INDEXES.len() as u64);
    for (n, (_, sql)) in PLAY_INDEXES.iter().enumerate() {
        tx.execute_batch(sql)?;
        report(Step::Indexes, n as u64 + 1, PLAY_INDEXES.len() as u64);
    }

    report(Step::Check, 0, plays);
    // The plays: every one went through the rewrite (it wrote as many rows as there are), there are as many as there
    // were, and no id is outside its server's, asked of the indexes just built. Walking the table for it read the whole
    // history once more, which on a hard disk is most of what an update costs.
    let now = count("playbacks")?;
    if now != plays || done != plays {
        bail!("there were {plays} plays before the update, {done} were rewritten and there are {now} after it");
    }
    if let Some(column) = plays_outside(tx, server)? {
        bail!("plays were left whose {column} has no server");
    }
    // Everything else, which is small beside the plays: every id there is.
    let left = without_a_server_in(tx, server, &["playbacks"])?;
    if let Some((table, column, n)) = left.first() {
        bail!("{n} ids in {table}.{column} were left without a server");
    }
    report(Step::Check, plays, plays);
    Ok(())
}

/// The first of the plays' indexed id columns that holds an id outside `server`'s, if one does: each asked of its own
/// index, as two places in it (before the server's ids and after them), never of the table.
fn plays_outside(tx: &Connection, server: i64) -> Result<Option<&'static str>> {
    // Every id of the server begins `<server>:`, so it sorts from that text up to, not including, `<server>;`.
    let (from, to) = (format!("{server}:"), format!("{server};"));
    for column in PLAYS_OUTSIDE {
        let found: bool = tx.query_row(&plays_outside_sql(column), params![from, to], |r| r.get(0))?;
        if found {
            return Ok(Some(column));
        }
    }
    Ok(None)
}

/// The plays' id columns an index begins with.
const PLAYS_OUTSIDE: [&str; 3] = ["user_id", "item_id", "series_id"];

fn plays_outside_sql(column: &str) -> String {
    format!("SELECT EXISTS(SELECT 1 FROM playbacks WHERE {column} < ?1 AND {column} <> '') OR EXISTS(SELECT 1 FROM playbacks WHERE {column} >= ?2)")
}

/// Whether the schema has `table` yet: the update runs at 47, and tables made after it are listed too.
fn exists(conn: &Connection, table: &str) -> Result<bool> {
    Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)", [table], |r| r.get(0))?)
}

/// One text column, rewritten row by row with a rule: only the rows the rule changes are written.
fn each(tx: &Connection, table: &str, column: &str, rule: impl Fn(&str) -> String) -> Result<()> {
    let rows: Vec<(String, String)> = {
        let mut stmt = tx.prepare(&format!("SELECT DISTINCT {column}, {column} FROM {table} WHERE {column} IS NOT NULL"))?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<crate::db::rusqlite::Result<_>>()?
    };
    let mut write = tx.prepare(&format!("UPDATE {table} SET {column} = ?1 WHERE {column} = ?2"))?;
    for (was, _) in rows {
        let now = rule(&was);
        if now != was {
            write.execute(params![now, was]).with_context(|| format!("giving {table}.{column} its server"))?;
        }
    }
    Ok(())
}

fn parts_of_the_library(tx: &Connection, server: i64) -> Result<()> {
    each(tx, "health_findings", "key", |k| finding_key(server, k))?;
    each(tx, "health_findings", "evidence", |e| evidence(server, e))?;
    each(tx, "health_libraries", "key", |k| finding_key(server, k))?;
    each(tx, "health_dismissed", "key", |k| finding_key(server, k))?;
    Ok(())
}

fn parts_about_people(tx: &Connection, server: i64) -> Result<()> {
    each(tx, "users", "access_libraries", |l| library_list(server, l))?;
    each(tx, "security_alerts", "dedupe", |k| alert_key(server, k))?;
    each(tx, "notify_events", "dedupe", |k| event_key(server, k))?;
    each(tx, "notify_events", "link", |l| event_link(server, l))?;
    // The audit log, by kind: only the kinds that name a person, a title or a finding are read at all.
    let kinds = AUDIT_KINDS.map(|k| format!("'{k}'")).join(", ");
    let rows: Vec<(i64, String, Option<String>, String)> = {
        let mut stmt = tx.prepare(&format!("SELECT id, kind, target, detail FROM audit WHERE kind IN ({kinds})"))?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<crate::db::rusqlite::Result<_>>()?
    };
    let mut write = tx.prepare("UPDATE audit SET target = ?1, detail = ?2 WHERE id = ?3")?;
    for (id, kind, target, detail) in rows {
        let (new_target, new_detail) = audit_entry(server, &kind, target.as_deref(), &detail);
        if new_target != target || new_detail != detail {
            write.execute(params![new_target, new_detail, id])?;
        }
    }
    Ok(())
}

/// Every plain id column that still holds an id without `server` in front: (table, column, how many). What the update
/// ends on, and what a test walks a whole database with.
#[cfg(test)]
pub fn without_a_server(conn: &Connection, server: i64) -> Result<Vec<(String, String, i64)>> {
    without_a_server_in(conn, server, &[])
}

/// `without_a_server`, leaving the named tables out.
fn without_a_server_in(conn: &Connection, server: i64, but: &[&str]) -> Result<Vec<(String, String, i64)>> {
    let mut left = vec![];
    for (table, columns) in ID_COLUMNS.iter().filter(|(table, _)| !but.contains(table)) {
        // A table made by a later migration is not there yet while the update runs.
        if !exists(conn, table)? {
            continue;
        }
        let wrong: Vec<String> = columns.iter().map(|c| format!("SUM({c} <> '' AND {c} NOT GLOB '{server}:*')")).collect();
        let counts: Vec<Option<i64>> = conn.query_row(&format!("SELECT {} FROM {table}", wrong.join(", ")), [], |r| (0..columns.len()).map(|i| r.get(i)).collect())?;
        for (column, n) in columns.iter().zip(counts) {
            if let Some(n) = n.filter(|n| *n > 0) {
                left.push((table.to_string(), column.to_string(), n));
            }
        }
    }
    Ok(left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plays_import_id_gets_the_server_only_where_it_holds_a_user() {
        assert_eq!(source_id(1, "restored:9a3f0c52:1700000000:1700003600"), "restored:1:9a3f0c52:1700000000:1700003600");
        assert_eq!(source_id(1, "tautulli:482:9a3f0c52:1700000000"), "tautulli:482:1:9a3f0c52:1700000000");
        assert_eq!(source_id(1, "tautulli:482"), "tautulli:482", "the plain form is the tracker's own row");
        assert_eq!(source_id(1, "jellystat:0004d0b5-9e19-461f-a126-e3a08a814c33"), "jellystat:0004d0b5-9e19-461f-a126-e3a08a814c33");
        assert_eq!(source_id(1, "streamystats:11111111-1111-1111-1111-111111111111"), "streamystats:11111111-1111-1111-1111-111111111111");
        assert_eq!(source_id(1, "restored::1700000000:1700003600"), "restored::1700000000:1700003600", "a play of nobody stays nobody's");
        assert_eq!(source_id(1, "restored:"), "restored:");
        assert_eq!(source_id(1, "tautulli:482:"), "tautulli:482:");
        assert_eq!(source_id(1, "tautulli:482::1700000000"), "tautulli:482::1700000000");
        assert_eq!(source_id(2, "restored:9a3f0c52:1:2"), "restored:2:9a3f0c52:1:2");
        assert_eq!(source_id(1, &source_id(1, "restored:9a3f0c52:1:2")), "restored:1:9a3f0c52:1:2", "given twice, it is given once");
        assert_eq!(source_id(1, &source_id(1, "tautulli:482:9a3f0c52:17")), "tautulli:482:1:9a3f0c52:17");
    }

    /// The plays are rewritten in SQL, and a backup's rows in Rust: one rule, said twice, held together here.
    #[test]
    fn the_sql_for_a_plays_import_id_says_what_the_rule_says() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE playbacks(id INTEGER PRIMARY KEY, source_id TEXT)").unwrap();
        let ids = [
            "restored:9a3f0c52:1700000000:1700003600", "restored::1:2", "restored:", "restored:x", "tautulli:482", "tautulli:482:9a3f0c52:1700000000",
            "tautulli:482:", "tautulli:482::17", "tautulli::9a3f0c52:17", "tautulli:", "jellystat:0004d0b5-9e19", "streamystats:1111-2222", "Restored:9a3f0c52:1:2",
            "restored:plex:1:2", "", "live", "tautulli:5:u:1:2:3",
        ];
        for (n, id) in ids.iter().enumerate() {
            c.execute("INSERT INTO playbacks(id, source_id) VALUES (?1, ?2)", params![n as i64, id]).unwrap();
        }
        c.execute("INSERT INTO playbacks(id, source_id) VALUES (999, NULL)", []).unwrap();
        c.execute(&format!("UPDATE playbacks SET {}", source_id_sql(1)), []).unwrap();
        for (n, id) in ids.iter().enumerate() {
            let now: String = c.query_row("SELECT source_id FROM playbacks WHERE id = ?1", [n as i64], |r| r.get(0)).unwrap();
            assert_eq!(now, source_id(1, id), "{id}");
        }
        assert_eq!(c.query_row("SELECT source_id FROM playbacks WHERE id = 999", [], |r| r.get::<_, Option<String>>(0)).unwrap(), None, "a play seen live has none");
    }

    #[test]
    fn keys_that_name_a_person_or_a_title_name_them_with_their_server() {
        assert_eq!(alert_key(1, "travel:9a3f0c52:play:2"), "travel:1:9a3f0c52:play:2");
        assert_eq!(alert_key(1, "travel:9a3f0c52:event:8841"), "travel:1:9a3f0c52:event:8841");
        assert_eq!(alert_key(1, "travel:9a3f0c52:17"), "travel:1:9a3f0c52:17", "the form before sightings were named");
        assert_eq!(alert_key(1, "country:9a3f0c52:FR"), "country:1:9a3f0c52:FR");
        assert_eq!(alert_key(1, "country:"), "country:");
        assert_eq!(alert_key(1, "something:else"), "something:else");
        assert_eq!(alert_key(1, &alert_key(1, "country:9a3f0c52:FR")), "country:1:9a3f0c52:FR");

        assert_eq!(event_key(1, "notify:travel:9a3f0c52:play:2"), "notify:travel:1:9a3f0c52:play:2");
        assert_eq!(event_key(1, "notify:country:9a3f0c52:FR"), "notify:country:1:9a3f0c52:FR");
        assert_eq!(event_key(1, "notify:new_items:c41d77aa:20714"), "notify:new_items:1:c41d77aa:20714");
        assert_eq!(event_key(1, "notify:recap:2026:9a3f0c52"), "notify:recap:2026:1:9a3f0c52");
        assert_eq!(event_key(1, "notify:watchlist:9a3f0c52:c41d77aa"), "notify:watchlist:1:9a3f0c52:1:c41d77aa");
        for no_id in ["notify:task:sync_libraries:20714", "notify:backup:write:20714", "notify:down:Sonarr", "notify:back:Sonarr:3", "notify:request:2:481",
            "notify:play:start:48211:0", "notify:signins:user:alice:1927000", "notify:recap:2026:", "notify:new_items::20714", "unrelated"] {
            assert_eq!(event_key(1, no_id), no_id);
        }
        for key in ["notify:new_items:c41d77aa:20714", "notify:recap:2026:9a3f0c52", "notify:watchlist:9a3f0c52:c41d77aa", "notify:travel:9a3f0c52:play:2"] {
            assert_eq!(event_key(1, &event_key(1, key)), event_key(1, key), "{key}, given twice");
        }

        assert_eq!(event_link(1, "/items/c41d77aa"), "/items/1:c41d77aa");
        assert_eq!(event_link(1, "/items/1:c41d77aa"), "/items/1:c41d77aa");
        assert_eq!(event_link(1, "/recap?year=2026"), "/recap?year=2026");
        assert_eq!(event_link(1, "/items/"), "/items/");
        assert_eq!(event_link(1, "/security"), "/security");
    }

    #[test]
    fn a_findings_key_names_its_title_with_the_server_and_capacitys_are_left() {
        for (was, now) in [
            ("gap:c41d77aa:2", "gap:1:c41d77aa:2"),
            ("episode_drift:c41d77aa", "episode_drift:1:c41d77aa"),
            ("season_drift:c41d77aa", "season_drift:1:c41d77aa"),
            ("thin:c41d77aa", "thin:1:c41d77aa"),
            ("thin:c41d77aa:1", "thin:1:c41d77aa:1"),
            ("dub:c41d77aa:eng", "dub:1:c41d77aa:eng"),
            ("unidentified:c41d77aa", "unidentified:1:c41d77aa"),
            ("copies:c41d77aa", "copies:1:c41d77aa"),
            ("versions:c41d77aa", "versions:1:c41d77aa"),
            ("capacity:scan_busy", "capacity:scan_busy"),
            ("capacity:runway:/media/films, /media/shows", "capacity:runway:/media/films, /media/shows"),
            ("gap:", "gap:"),
            ("no colon", "no colon"),
        ] {
            assert_eq!(finding_key(1, was), now);
            assert_eq!(finding_key(1, now), now, "{was}, given twice");
        }
    }

    #[test]
    fn evidence_and_a_library_list_name_their_ids_with_the_server() {
        let thin = r#"{"bitrate":900000,"episodes":[{"id":"e1","name":"Pilot"},{"id":"e2","name":"Two"}]}"#;
        let v: Value = serde_json::from_str(&evidence(1, thin)).unwrap();
        assert_eq!((v["episodes"][0]["id"].as_str(), v["episodes"][1]["id"].as_str(), v["episodes"][0]["name"].as_str(), v["bitrate"].as_i64()), (Some("1:e1"), Some("1:e2"), Some("Pilot"), Some(900000)));
        let copies = r#"{"files":[{"id":"m1","library_id":"films","path":"/media/a.mkv"},{"id":"m2","library_id":"uhd"}]}"#;
        let v: Value = serde_json::from_str(&evidence(1, copies)).unwrap();
        assert_eq!((v["files"][0]["id"].as_str(), v["files"][0]["library_id"].as_str(), v["files"][1]["library_id"].as_str(), v["files"][0]["path"].as_str()), (Some("1:m1"), Some("1:films"), Some("1:uhd"), Some("/media/a.mkv")));
        let shows = r#"{"examples":[{"season":1,"files":[{"id":"e9","library_id":"shows"}]}]}"#;
        let v: Value = serde_json::from_str(&evidence(1, shows)).unwrap();
        assert_eq!((v["examples"][0]["files"][0]["id"].as_str(), v["examples"][0]["files"][0]["library_id"].as_str(), v["examples"][0]["season"].as_i64()), (Some("1:e9"), Some("1:shows"), Some(1)));
        assert_eq!(evidence(1, r#"{"missing":[3,4]}"#), r#"{"missing":[3,4]}"#, "evidence without an id is as it was");
        assert_eq!(evidence(1, "not json"), "not json");
        assert_eq!(evidence(1, &evidence(1, copies)), evidence(1, copies), "given twice");

        assert_eq!(library_list(1, r#"["films","shows"]"#), r#"["1:films","1:shows"]"#);
        assert_eq!(library_list(1, "[]"), "[]");
        assert_eq!(library_list(1, "not json"), "not json");
        assert_eq!(library_list(1, r#"["1:films"]"#), r#"["1:films"]"#);
    }

    #[test]
    fn an_audit_entry_is_rewritten_by_what_its_kind_is_about() {
        let entry = |kind: &str, target: Option<&str>, detail: &str| audit_entry(1, kind, target, detail);
        for kind in ABOUT_A_PERSON {
            assert_eq!(entry(kind, Some("9a3f0c52"), "{}"), (Some("1:9a3f0c52".into()), "{}".into()), "{kind}");
        }
        assert_eq!(entry("permissions_changed", Some("defaults"), r#"{"permissions":[]}"#).0.as_deref(), Some("defaults"), "everybody's permissions are nobody's id");
        assert_eq!(entry("title_located", Some("plex:12"), r#"{"plays":3,"to":"c41d77aa"}"#), (Some("1:plex:12".into()), r#"{"plays":3,"to":"1:c41d77aa"}"#.into()));
        assert_eq!(entry("finding_dismissed", Some("gap:c41d77aa:2"), r#"{"note":"never aired"}"#), (Some("gap:1:c41d77aa:2".into()), r#"{"note":"never aired"}"#.into()));
        assert_eq!(entry("finding_undismissed", Some("capacity:scan_busy"), "{}").0.as_deref(), Some("capacity:scan_busy"));
        assert_eq!(entry("key_revoked", Some("7"), r#"{"name":"phone","owner_id":"9a3f0c52"}"#), (Some("7".into()), r#"{"name":"phone","owner_id":"1:9a3f0c52"}"#.into()));
        // What is a number, a file or a word stays one, whatever it looks like.
        for (kind, target) in [("key_used", "7"), ("alert_resolved", "all"), ("task_run", "geoip"), ("backup_made", "finstats-backup-20261216-120000.jsonl.gz"), ("play_deleted", "48211"), ("import_started", "jellystat"), ("service_changed", "2")] {
            assert_eq!(entry(kind, Some(target), r#"{"name":"x"}"#), (Some(target.into()), r#"{"name":"x"}"#.into()), "{kind}");
        }
        assert_eq!(entry("sign_in", None, "{}"), (None, "{}".into()));
        assert_eq!(entry("key_revoked", Some("7"), "not json").1, "not json");
        for kind in AUDIT_KINDS {
            assert!(crate::audit::KINDS.contains(&kind), "{kind} is no kind of audit entry");
        }
    }

    #[test]
    fn a_server_is_called_what_jellyfin_calls_it_unless_the_owner_named_it() {
        let c = crate::db::test_conn();
        assert_eq!(named(&c, 1).unwrap(), Some(("Jellyfin".into(), String::new())), "before it has answered");
        heard(&c, 1, Some("Home Cinema"), Some("10.11.0"), Some("0A1B2C3D-0000-4000-8000-00000000BEEF")).unwrap();
        assert_eq!(named(&c, 1).unwrap(), Some(("Home Cinema".into(), "10.11.0".into())));
        assert_eq!(all(&c, "SELECT jellyfin_id FROM servers"), ["0a1b2c3d00004000800000000000beef"], "its own id, written one way");
        heard(&c, 1, None, Some("10.11.1"), None).unwrap();
        assert_eq!(named(&c, 1).unwrap(), Some(("Home Cinema".into(), "10.11.1".into())), "what it did not say is as it was");
        heard(&c, 1, Some("  "), None, Some("")).unwrap();
        assert_eq!(all(&c, "SELECT name || '|' || jellyfin_id FROM servers"), ["Home Cinema|0a1b2c3d00004000800000000000beef"], "an empty answer names nothing");
        c.execute("UPDATE servers SET custom_name = 'Living room'", []).unwrap();
        heard(&c, 1, Some("Home Cinema 2"), None, None).unwrap();
        assert_eq!(named(&c, 1).unwrap().unwrap().0, "Living room", "the owner's own name stands");
        assert_eq!(all(&c, "SELECT name FROM servers"), ["Home Cinema 2"], "and Jellyfin's is still kept under it");
        c.execute("UPDATE servers SET custom_name = '  '", []).unwrap();
        assert_eq!(named(&c, 1).unwrap().unwrap().0, "Home Cinema 2", "a name of nothing is no name");
        assert_eq!(named(&c, 2).unwrap(), None);
    }

    #[test]
    fn a_row_of_an_old_backup_gets_its_server_as_the_table_would() {
        use serde_json::json;
        let filed = |mut line: Value| { file_row(1, &mut line); line["r"].clone() };
        assert_eq!(filed(json!({ "t": "playbacks", "r": { "id": 7, "user_id": "9a3f0c52", "item_id": "plex:12", "series_id": null, "season_id": "", "library_id": "films", "source_id": "restored:9a3f0c52:1:2", "device_id": "tv-1", "user_name": "alice" } })),
            json!({ "id": 7, "user_id": "1:9a3f0c52", "item_id": "1:plex:12", "series_id": null, "season_id": "", "library_id": "1:films", "source_id": "restored:1:9a3f0c52:1:2", "device_id": "tv-1", "user_name": "alice" }));
        assert_eq!(filed(json!({ "t": "security_alerts", "r": { "user_id": "9a3f0c52", "dedupe": "travel:9a3f0c52:play:2", "resolved_by": "alice" } })), json!({ "user_id": "1:9a3f0c52", "dedupe": "travel:1:9a3f0c52:play:2", "resolved_by": "alice" }));
        assert_eq!(filed(json!({ "t": "health_dismissed", "r": { "key": "gap:5e01:2", "by": "alice" } })), json!({ "key": "gap:1:5e01:2", "by": "alice" }));
        assert_eq!(filed(json!({ "t": "audit", "r": { "kind": "title_located", "user_id": "9a3f0c52", "target": "plex:12", "detail": "{\"plays\":1,\"to\":\"c41d77aa\"}" } })),
            json!({ "kind": "title_located", "user_id": "1:9a3f0c52", "target": "1:plex:12", "detail": "{\"plays\":1,\"to\":\"1:c41d77aa\"}" }));
        assert_eq!(filed(json!({ "t": "audit", "r": { "kind": "key_used", "user_id": null, "target": "7", "detail": "{}" } })), json!({ "kind": "key_used", "user_id": null, "target": "7", "detail": "{}" }));
        assert_eq!(filed(json!({ "t": "playback_events", "r": { "playback_id": 7, "kind": "pause" } })), json!({ "playback_id": 7, "kind": "pause" }), "a table without ids is as it was");
        assert_eq!(filed(json!({ "t": "settings", "r": { "key": "settings", "value": "{}" } })), json!({ "key": "settings", "value": "{}" }));
        let mut odd = json!({ "t": "playbacks" });
        file_row(1, &mut odd);
        assert_eq!(odd, json!({ "t": "playbacks" }), "a line that is no row is left for the restore to refuse");
    }

    /// The update rewrites the tables; a restore rewrites the rows of an old backup. Two ways to the same place: what an
    /// old backup of a database brings into an empty FinStats is what the update makes of that database.
    #[test]
    fn restoring_an_old_backup_ends_where_updating_the_database_does() {
        use serde_json::json;
        let mut old = before();
        // At a time a server could have run: a restore keeps no play from 1970.
        old.execute_batch(
            "UPDATE playbacks SET started_at = started_at + 1700000000, ended_at = ended_at + 1700000000;
             UPDATE playback_events SET at = at + 1700000000;
             UPDATE server_events SET date = date + 1700000000;
             UPDATE devices SET first_seen = first_seen + 1700000000, last_seen = last_seen + 1700000000;",
        )
        .unwrap();
        // The file a 2.4 would have written: the header, then every row of every table a backup holds.
        let mut lines = vec![json!({ "finstats_backup": 1, "app_version": "2.4.1" }).to_string()];
        for table in crate::backup::TABLES {
            // A table made after 2.4 (the recommendations') had nothing to back up.
            let columns = all(&old, &format!("SELECT name FROM pragma_table_info('{table}')"));
            if columns.is_empty() {
                continue;
            }
            let object = columns.iter().map(|c| format!("'{c}', \"{c}\"")).collect::<Vec<_>>().join(", ");
            for row in all(&old, &format!("SELECT json_object({object}) FROM {table}")) {
                lines.push(format!("{{\"t\":\"{table}\",\"r\":{row}}}"));
            }
        }
        let tmp = std::env::temp_dir().join(format!("finstats-servers-restore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("old.jsonl"), lines.join("\n") + "\n").unwrap();
        let target = crate::db::Db::open(&tmp.join("target.db")).unwrap();
        // A title the owner pointed plays at comes back only where the library has it.
        target.conn().unwrap().execute_batch("INSERT INTO items(id, type, name, updated_at) VALUES ('1:c41d77aa', 'Movie', 'Big Buck Bunny', 1)").unwrap();
        crate::backup::restore(&target, &tmp.join("old.jsonl"), false, None).unwrap();
        update(&mut old).unwrap();
        // A restore ends by attaching plays to the titles the owner pointed them at, as every start does after an update.
        crate::relink::relink_orphans(&old, 600).unwrap();
        let restored = target.conn().unwrap();
        // What both hold, the same way on each side. A play seen live comes back as a restored one, so its import id is
        // left out; the rest of a restore's own marks (a note of where an audit row came from) are not ids.
        for (table, what) in [
            ("playbacks", "user_id || '|' || item_id || '|' || COALESCE(series_id, '') || '|' || COALESCE(season_id, '') || '|' || started_at || '|' || CASE WHEN source = 'live' THEN '' ELSE COALESCE(source_id, '') END"),
            ("manual_seen", "user_id || '|' || item_id"),
            ("devices", "device_id || '|' || user_id"),
            ("server_events", "id || '|' || COALESCE(user_id, '') || '|' || COALESCE(item_id, '')"),
            ("security_alerts", "user_id || '|' || dedupe"),
            ("audit", "kind || '|' || COALESCE(user_id, '') || '|' || COALESCE(target, '') || '|' || COALESCE(json_extract(detail, '$.to'), '') || '|' || COALESCE(json_extract(detail, '$.owner_id'), '')"),
            ("watchlist", "user_id || '|' || COALESCE(item_id, '') || '|' || title"),
            ("health_dismissed", "key || '|' || fingerprint"),
            ("appearance", "user_id"),
            ("welcomed", "user_id"),
            ("key_templates", "user_id || '|' || name"),
        ] {
            let read = |c: &Connection| { let mut rows = all(c, &format!("SELECT {what} FROM {table}")); rows.sort(); rows };
            assert_eq!(read(&restored), read(&old), "{table}");
        }
        // The choice whose title the library has came back, and names it as the update does.
        assert_eq!(all(&restored, "SELECT from_id || '>' || to_id || '>' || COALESCE(by, '-') FROM located ORDER BY at"), all(&old, "SELECT from_id || '>' || to_id || '>' || COALESCE(by, '-') FROM located ORDER BY at"));
        assert_eq!(without_a_server(&restored, 1).unwrap(), vec![]);
        drop(restored);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A database as 2.4 and the builds of 2.5 before this left it: every table with rows, ids without a server.
    fn before() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        for m in &crate::db::MIGRATIONS[..46] {
            c.execute_batch(m).unwrap();
        }
        c.execute_batch(
            r#"
            INSERT INTO settings(key, value) VALUES ('server_name', 'Home Cinema'), ('server_version', '10.11.0'), ('jellyfin_url', 'http://192.168.1.10:8096'), ('app_version', '2.4.1');
            INSERT INTO users(id, name, is_admin, updated_at, access_all, access_libraries) VALUES
              ('9a3f0c52', 'alice', 1, 100, 1, '[]'), ('e07b91d4', 'bob', 0, 100, 0, '["films","shows"]'), ('00aa', 'carol', 0, 100, NULL, NULL);
            INSERT INTO libraries(id, name, updated_at) VALUES ('films', 'Films', 100), ('shows', 'Shows', 100);
            INSERT INTO items(id, library_id, type, name, series_id, season_id, updated_at) VALUES
              ('c41d77aa', 'films', 'Movie', 'Big Buck Bunny', NULL, NULL, 100),
              ('5e01', 'shows', 'Series', 'The Rookery', NULL, NULL, 100),
              ('5ea1', 'shows', 'Season', 'Season 1', '5e01', NULL, 100),
              ('e101', 'shows', 'Episode', 'Pilot', '5e01', '5ea1', 100);
            INSERT INTO item_people(item_id, person_id, kind, name, sort) VALUES ('c41d77aa', 'ada0', 'Actor', 'Ada Example', 0);
            INSERT INTO item_external(item_id, source, value) VALUES ('c41d77aa', 'Tmdb', '10378');
            INSERT INTO user_items(user_id, item_id, played) VALUES ('9a3f0c52', 'c41d77aa', 1);
            INSERT INTO visible_items(user_id, item_id) VALUES ('e07b91d4', 'c41d77aa');
            INSERT INTO playbacks(id, source, source_id, user_id, user_name, item_id, item_name, item_type, series_id, season_id, library_id, started_at, ended_at, duration_s, deleted_at) VALUES
              (1, 'live', NULL, '9a3f0c52', 'alice', 'c41d77aa', 'Big Buck Bunny', 'Movie', NULL, NULL, 'films', 1000, 1600, 600, NULL),
              (2, 'live', NULL, 'e07b91d4', 'bob', 'e101', 'Pilot', 'Episode', '5e01', '5ea1', 'shows', 2000, 2600, 600, NULL),
              (3, 'jellystat', 'jellystat:0004d0b5-9e19-461f-a126-e3a08a814c33', '9a3f0c52', 'alice', 'e101', 'Pilot', 'Episode', '5e01', '', 'shows', 3000, 3600, 600, NULL),
              (4, 'live', 'restored:e07b91d4:4000:4600', 'e07b91d4', 'bob', 'c41d77aa', 'Big Buck Bunny', 'Movie', NULL, NULL, 'films', 4000, 4600, 600, NULL),
              (5, 'tautulli', 'tautulli:482', '9a3f0c52', 'alice', 'plex:12', 'Sintel', 'Movie', NULL, NULL, NULL, 5000, 5600, 600, NULL),
              (6, 'tautulli', 'tautulli:483:e07b91d4:6000', 'e07b91d4', 'bob', 'plex:30:0f3a9c11d2e4', 'An Episode', 'Episode', 'plex:9', NULL, NULL, 6000, 6600, 600, NULL),
              (7, 'streamystats', 'streamystats:11111111-1111-1111-1111-111111111111', '9a3f0c52', 'alice', 'deadbeef', 'A Title Since Removed', 'Movie', NULL, NULL, NULL, 7000, 7600, 600, 7700),
              (90, 'live', NULL, 'e07b91d4', 'bob', 'c41d77aa', 'Big Buck Bunny', 'Movie', NULL, NULL, 'films', 9000, 9600, 600, NULL);
            INSERT INTO playback_events(playback_id, at, kind, position_s) VALUES (1, 1100, 'pause', 100), (90, 9100, 'seek', 50);
            UPDATE playbacks SET group_id = 1 WHERE id IN (1, 90);
            INSERT INTO devices(device_id, user_id, device_name, first_seen, last_seen) VALUES ('tv-1', '9a3f0c52', 'TV', 1, 2);
            INSERT INTO server_events(id, date, name, user_id, item_id) VALUES (8841, 1000, 'alice signed in', '9a3f0c52', NULL), (8842, 1001, 'a scan ran', NULL, NULL), (8843, 1002, 'played', 'e07b91d4', 'c41d77aa');
            INSERT INTO manual_seen(user_id, item_id, created_at) VALUES ('9a3f0c52', 'e101', 5);
            INSERT INTO located(from_id, to_id, at, by) VALUES ('plex:12', 'c41d77aa', 10, '9a3f0c52'), ('deadbeef', 'c41d77aa', 11, NULL);
            INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES ('hash-a', '9a3f0c52', 'alice', 1, 1, 9999999999);
            INSERT INTO api_keys(token_hash, user_id, name, created_at) VALUES ('hash-k', 'e07b91d4', 'phone', 1);
            INSERT INTO key_templates(user_id, name, created_at) VALUES ('e07b91d4', 'Reader', 1);
            INSERT INTO user_permissions(user_id, permissions, updated_at) VALUES ('e07b91d4', '["see_everyone"]', 1);
            INSERT INTO public_profiles(user_id, token, created_at, updated_at) VALUES ('9a3f0c52', 'tok', 1, 1);
            INSERT INTO appearance(user_id, finui_preset, updated_at) VALUES ('9a3f0c52', 'preset', 1);
            INSERT INTO welcomed(user_id, at) VALUES ('9a3f0c52', 1);
            INSERT INTO watchlist(user_id, kind, item_id, tmdb_id, title, added_at) VALUES ('9a3f0c52', 'Movie', 'c41d77aa', NULL, 'Big Buck Bunny', 1), ('9a3f0c52', 'Movie', NULL, '9761', 'Elephants Dream', 2);
            INSERT INTO audit(at, kind, user_id, target, detail) VALUES
              (1, 'sign_in', '9a3f0c52', NULL, '{}'),
              (2, 'permissions_changed', '9a3f0c52', 'e07b91d4', '{"permissions":["see_everyone"]}'),
              (3, 'permissions_changed', '9a3f0c52', 'defaults', '{"permissions":[]}'),
              (4, 'title_located', '9a3f0c52', 'plex:12', '{"plays":1,"to":"c41d77aa"}'),
              (5, 'finding_dismissed', '9a3f0c52', 'gap:5e01:2', '{"note":"never aired"}'),
              (6, 'key_revoked', '9a3f0c52', '1', '{"name":"phone","owner_id":"e07b91d4"}'),
              (7, 'key_used', NULL, '1', '{}'),
              (8, 'sign_in_failed', NULL, NULL, '{}');
            INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (1, 'seerr', 'Seerr', 'http://192.168.1.11:5055', 'k', 1);
            INSERT INTO requests(service_id, request_id, media_type, status, media_status, requested_at, updated_at, jellyfin_user_id, jellyfin_media_id, user_id, item_id) VALUES
              (1, 4, 'movie', 2, 5, 1, 1, 'e07b91d4', 'c41d77aa', 'e07b91d4', 'c41d77aa'), (1, 5, 'tv', 1, 1, 1, 1, NULL, NULL, NULL, NULL);
            INSERT INTO upcoming(service_id, kind, external_id, release, title, arr_media_id, item_id) VALUES (1, 'episode', 1, 'air', 'Next', 1, '5e01'), (1, 'movie', 2, 'cinema', 'Soon', 2, NULL);
            INSERT INTO notify_targets(kind, name, url, owner_id, created_at) VALUES ('ntfy', 'mine', 'https://ntfy.example/x', 'e07b91d4', 1), ('ntfy', 'the server''s', 'https://ntfy.example/y', NULL, 1);
            INSERT INTO notify_events(kind, severity, at, created_at, dedupe, user_id, title, body, link) VALUES
              ('new_items', 'info', 1, 1, 'notify:new_items:c41d77aa:20714', NULL, 't', 'b', '/items/c41d77aa'),
              ('recap_ready', 'info', 1, 1, 'notify:recap:2026:9a3f0c52', '9a3f0c52', 't', 'b', '/recap?year=2026'),
              ('watchlist', 'info', 1, 1, 'notify:watchlist:9a3f0c52:c41d77aa', '9a3f0c52', 't', 'b', '/items/c41d77aa'),
              ('task_failed', 'warn', 1, 1, 'notify:task:sync_users:20714', NULL, 't', 'b', NULL);
            INSERT INTO security_alerts(kind, severity, user_id, user_name, at, dedupe, details, created_at) VALUES
              ('impossible_travel', 'high', 'e07b91d4', 'bob', 1, 'travel:e07b91d4:play:2', '{}', 1), ('new_country', 'medium', 'e07b91d4', 'bob', 1, 'country:e07b91d4:FR', '{}', 1);
            INSERT INTO health_findings(key, kind, item_id, title, evidence, fingerprint, found_at) VALUES
              ('gap:5e01:2', 'gap', '5e01', 'The Rookery', '{"missing":[2]}', 'f1', 1),
              ('copies:c41d77aa', 'copies', 'c41d77aa', 'Big Buck Bunny', '{"files":[{"id":"c41d77aa","library_id":"films"},{"id":"c41d77ab","library_id":"films"}]}', 'f2', 1);
            INSERT INTO health_libraries(key, library_id) VALUES ('gap:5e01:2', 'shows'), ('copies:c41d77aa', 'films');
            INSERT INTO health_dismissed(key, fingerprint, at, by) VALUES ('gap:5e01:2', 'f1', 1, 'alice'), ('capacity:scan_busy', 'every 3600 s', 1, 'alice');
            INSERT INTO capacity_findings(key, kind, title, evidence, fingerprint, found_at) VALUES ('capacity:scan_busy', 'scan_busy', 't', '{}', 'every 3600 s', 1);
            "#,
        )
        .unwrap();
        c
    }

    /// The update as `db.rs` runs it: migration 47 and what follows it, in one transaction.
    fn update(c: &mut Connection) -> Result<()> {
        let tx = c.transaction()?;
        crate::db::apply(&tx, 46, &silent)?;
        tx.commit()?;
        Ok(())
    }

    fn all(c: &Connection, sql: &str) -> Vec<String> {
        c.prepare(sql).unwrap().query_map([], |r| r.get::<_, Option<String>>(0)).unwrap().map(|v| v.unwrap().unwrap_or_else(|| "NULL".into())).collect()
    }

    #[test]
    fn the_update_files_every_id_under_the_first_server() {
        let mut c = before();
        update(&mut c).unwrap();
        assert_eq!(without_a_server(&c, 1).unwrap(), vec![], "ids left without a server");
        assert_eq!(all(&c, "SELECT id || ' ' || name FROM users ORDER BY name"), ["1:9a3f0c52 alice", "1:e07b91d4 bob", "1:00aa carol"]);
        assert_eq!(all(&c, "SELECT access_libraries FROM users ORDER BY name"), ["[]", r#"["1:films","1:shows"]"#, "NULL"]);
        assert_eq!(all(&c, "SELECT id || '|' || COALESCE(library_id, '') || '|' || COALESCE(series_id, '') || '|' || COALESCE(season_id, '') FROM items ORDER BY name"), [
            "1:c41d77aa|1:films||", "1:e101|1:shows|1:5e01|1:5ea1", "1:5ea1|1:shows|1:5e01|", "1:5e01|1:shows||",
        ]);
        assert_eq!(
            all(&c, "SELECT user_id || '|' || item_id || '|' || COALESCE(series_id, '-') || '|' || COALESCE(season_id, '-') || '|' || COALESCE(library_id, '-') || '|' || COALESCE(source_id, '-') FROM playbacks ORDER BY id"),
            [
                "1:9a3f0c52|1:c41d77aa|-|-|1:films|-",
                "1:e07b91d4|1:e101|1:5e01|1:5ea1|1:shows|-",
                "1:9a3f0c52|1:e101|1:5e01||1:shows|jellystat:0004d0b5-9e19-461f-a126-e3a08a814c33",
                "1:e07b91d4|1:c41d77aa|-|-|1:films|restored:1:e07b91d4:4000:4600",
                "1:9a3f0c52|1:plex:12|-|-|-|tautulli:482",
                "1:e07b91d4|1:plex:30:0f3a9c11d2e4|1:plex:9|-|-|tautulli:483:1:e07b91d4:6000",
                "1:9a3f0c52|1:deadbeef|-|-|-|streamystats:11111111-1111-1111-1111-111111111111",
                "1:e07b91d4|1:c41d77aa|-|-|1:films|-",
            ],
            "a play that names no season names none, and the tracker's own row ids are as they were"
        );
        assert_eq!(all(&c, "SELECT from_id || '>' || to_id || '>' || COALESCE(by, '-') FROM located ORDER BY at"), ["1:plex:12>1:c41d77aa>1:9a3f0c52", "1:deadbeef>1:c41d77aa>-"]);
        assert_eq!(all(&c, "SELECT COALESCE(target, '-') || ' ' || detail FROM audit ORDER BY at"), [
            "- {}",
            r#"1:e07b91d4 {"permissions":["see_everyone"]}"#,
            r#"defaults {"permissions":[]}"#,
            r#"1:plex:12 {"plays":1,"to":"1:c41d77aa"}"#,
            r#"gap:1:5e01:2 {"note":"never aired"}"#,
            r#"1 {"name":"phone","owner_id":"1:e07b91d4"}"#,
            "1 {}",
            "- {}",
        ]);
        assert_eq!(all(&c, "SELECT dedupe || ' ' || COALESCE(link, '-') FROM notify_events ORDER BY id"), [
            "notify:new_items:1:c41d77aa:20714 /items/1:c41d77aa",
            "notify:recap:2026:1:9a3f0c52 /recap?year=2026",
            "notify:watchlist:1:9a3f0c52:1:c41d77aa /items/1:c41d77aa",
            "notify:task:sync_users:20714 -",
        ]);
        assert_eq!(all(&c, "SELECT dedupe FROM security_alerts ORDER BY id"), ["travel:1:e07b91d4:play:2", "country:1:e07b91d4:FR"]);
        assert_eq!(all(&c, "SELECT key || ' ' || item_id || ' ' || evidence FROM health_findings ORDER BY key"), [
            r#"copies:1:c41d77aa 1:c41d77aa {"files":[{"id":"1:c41d77aa","library_id":"1:films"},{"id":"1:c41d77ab","library_id":"1:films"}]}"#,
            r#"gap:1:5e01:2 1:5e01 {"missing":[2]}"#,
        ]);
        assert_eq!(all(&c, "SELECT key || ' ' || library_id FROM health_libraries ORDER BY key"), ["copies:1:c41d77aa 1:films", "gap:1:5e01:2 1:shows"]);
        assert_eq!(all(&c, "SELECT key || ' ' || fingerprint || ' ' || by FROM health_dismissed ORDER BY key"), ["capacity:scan_busy every 3600 s alice", "gap:1:5e01:2 f1 alice"], "who set it aside is a name");
        assert_eq!(all(&c, "SELECT key FROM capacity_findings"), ["capacity:scan_busy"]);
        assert_eq!(all(&c, "SELECT COALESCE(owner_id, '-') FROM notify_targets ORDER BY id"), ["1:e07b91d4", "-"]);
        assert_eq!(all(&c, "SELECT COALESCE(jellyfin_user_id, '-') || '|' || COALESCE(jellyfin_media_id, '-') || '|' || COALESCE(user_id, '-') || '|' || COALESCE(item_id, '-') FROM requests ORDER BY request_id"), ["1:e07b91d4|1:c41d77aa|1:e07b91d4|1:c41d77aa", "-|-|-|-"]);
        assert_eq!(all(&c, "SELECT device_id || ' ' || user_id FROM devices"), ["tv-1 1:9a3f0c52"], "a device's id is the app's own");
        assert_eq!(all(&c, "SELECT person_id FROM item_people"), ["1:ada0"]);
    }

    #[test]
    fn the_update_changes_nothing_but_the_ids() {
        let mut c = before();
        let facts = |c: &Connection| {
            all(c, "SELECT id || '|' || source || '|' || user_name || '|' || item_name || '|' || started_at || '|' || ended_at || '|' || duration_s || '|' || COALESCE(group_id, 0) || '|' || COALESCE(deleted_at, 0) FROM playbacks ORDER BY id")
        };
        let (plays, events, sessions) = (facts(&c), all(&c, "SELECT playback_id || ' ' || at || ' ' || kind FROM playback_events ORDER BY id"), all(&c, "SELECT token_hash || ' ' || user_name || ' ' || expires_at FROM sessions"));
        let counts = |c: &Connection| -> Vec<String> {
            let tables = all(c, "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT IN ('servers', 'settings') ORDER BY name");
            tables.iter().map(|t| format!("{t} {}", c.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get::<_, i64>(0)).unwrap())).collect()
        };
        let before_counts = counts(&c);
        update(&mut c).unwrap();
        assert_eq!(facts(&c), plays, "a play's own number, its times, its group and the trash are as they were");
        assert_eq!(all(&c, "SELECT playback_id || ' ' || at || ' ' || kind FROM playback_events ORDER BY id"), events);
        assert_eq!(all(&c, "SELECT token_hash || ' ' || user_name || ' ' || expires_at FROM sessions"), sessions, "whoever was signed in still is");
        assert_eq!(counts(&c), before_counts, "no table gained or lost a row");
        assert_eq!(all(&c, "PRAGMA foreign_key_check").len(), 0);
        assert_eq!(all(&c, "PRAGMA integrity_check"), ["ok"]);
    }

    #[test]
    fn the_update_makes_the_first_server_from_what_the_settings_called_it() {
        let mut c = before();
        update(&mut c).unwrap();
        assert_eq!(all(&c, "SELECT id || '|' || name || '|' || COALESCE(version, '-') || '|' || COALESCE(jellyfin_id, '-') || '|' || COALESCE(custom_name, '-') || '|' || sign_in || '|' || play_links FROM servers"), ["1|Home Cinema|10.11.0|-|-|1|1"]);
        assert_eq!(all(&c, "SELECT key FROM settings WHERE key IN ('server_name', 'server_version')").len(), 0, "the name lives in one place");
        assert_eq!(all(&c, "SELECT value FROM settings WHERE key = 'jellyfin_url'"), ["http://192.168.1.10:8096"]);
        // An install that never finished setup has a first server all the same, waiting for its name.
        let mut fresh = Connection::open_in_memory().unwrap();
        for m in &crate::db::MIGRATIONS[..46] {
            fresh.execute_batch(m).unwrap();
        }
        update(&mut fresh).unwrap();
        assert_eq!(all(&fresh, "SELECT id || '|' || name FROM servers"), ["1|Jellyfin"]);
    }

    #[test]
    fn a_play_says_which_server_it_was_on_from_its_ids_alone() {
        let mut c = before();
        update(&mut c).unwrap();
        assert_eq!(all(&c, "SELECT DISTINCT CAST(server_id AS TEXT) FROM playbacks"), ["1"]);
        assert_eq!(all(&c, "SELECT DISTINCT CAST(server_id AS TEXT) FROM visible_playbacks"), ["1"], "the view of history has it too");
        c.execute_batch("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES ('live', '2:9a3f0c52', 'alice', '2:c41d77aa', 'Big Buck Bunny', 'Movie', 1, 2, 1)").unwrap();
        assert_eq!(all(&c, "SELECT CAST(server_id AS TEXT) FROM playbacks ORDER BY id DESC LIMIT 1"), ["2"], "nothing to remember when a play is written");
        assert!(c.execute("UPDATE playbacks SET server_id = 3", []).is_err(), "and nothing that could say otherwise");
        assert_eq!(all(&c, "SELECT DISTINCT CAST(server_id AS TEXT) FROM server_events"), ["1"]);
    }

    #[test]
    fn the_indexes_of_history_are_back_as_they_were_written() {
        let mut c = before();
        let indexes = |c: &Connection| all(c, "SELECT name || ': ' || sql FROM sqlite_master WHERE type = 'index' AND tbl_name = 'playbacks' AND sql IS NOT NULL ORDER BY name");
        let was = indexes(&c);
        update(&mut c).unwrap();
        assert_eq!(indexes(&c), was);
        let plan: String = c.query_row("EXPLAIN QUERY PLAN SELECT 1 FROM playbacks WHERE user_id = '1:9a3f0c52' AND item_id = '1:c41d77aa' AND started_at = 1000", [], |r| r.get(3)).unwrap();
        assert!(plan.contains("idx_pb_user_item"), "{plan}");
    }

    #[test]
    fn an_update_that_stops_part_way_leaves_the_database_as_it_was() {
        let dump = |c: &Connection| -> Vec<String> {
            let mut out = all(c, "SELECT type || ' ' || name || ' ' || COALESCE(sql, '') FROM sqlite_master ORDER BY 1");
            for t in all(c, "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name") {
                let cols = all(c, &format!("SELECT group_concat('quote(\"' || name || '\")', ' || ''|'' || ') FROM pragma_table_info('{t}')"));
                out.extend(all(c, &format!("SELECT '{t} ' || {} FROM {t} ORDER BY 1", cols[0])));
            }
            out.push(format!("user_version {}", c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap()));
            out
        };
        // Stopped at every step in turn, by the report of it.
        for stop_at in [Step::Plays, Step::Library, Step::Accounts, Step::Indexes, Step::Check] {
            let mut c = before();
            c.pragma_update(None, "user_version", 46).unwrap();
            let was = dump(&c);
            let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let tx = c.transaction().unwrap();
                crate::db::apply(&tx, 46, &|step, done, _| assert!(!(step == stop_at && done > 0), "the power went")).unwrap();
                tx.commit().unwrap();
            }));
            assert!(stopped.is_err(), "{stop_at:?} was never reached");
            assert_eq!(dump(&c), was, "stopped at {stop_at:?}");
            update(&mut c).unwrap();
            assert_eq!(without_a_server(&c, 1).unwrap(), vec![], "and the next start does it whole, after {stop_at:?}");
        }
    }

    #[test]
    fn an_update_reports_each_step_and_counts_its_plays() {
        use std::sync::Mutex;
        let said: Mutex<Vec<(Step, u64, u64)>> = Mutex::new(vec![]);
        let mut c = before();
        let tx = c.transaction().unwrap();
        crate::db::apply(&tx, 46, &|step, done, of| said.lock().unwrap().push((step, done, of))).unwrap();
        tx.commit().unwrap();
        let said = said.into_inner().unwrap();
        let order: Vec<Step> = said.iter().map(|s| s.0).fold(vec![], |mut seen, s| { if seen.last() != Some(&s) { seen.push(s); } seen });
        assert_eq!(order, [Step::Server, Step::Plays, Step::Library, Step::Accounts, Step::Indexes, Step::Check], "in the order the page lists them");
        assert!(said.contains(&(Step::Plays, 0, 8)) && said.contains(&(Step::Plays, 8, 8)), "{said:?}");
        assert!(said.contains(&(Step::Indexes, 6, 6)) && said.contains(&(Step::Check, 8, 8)), "{said:?}");
        for (step, done, of) in said {
            assert!(done <= of, "{step:?}: {done} of {of}");
        }
    }

    #[test]
    fn plays_whose_numbers_are_far_apart_are_all_rewritten() {
        let mut c = before();
        c.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 45000)
             INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
             SELECT 1000 + i * 977, 'live', '9a3f0c52', 'alice', 'c41d77aa', 'Big Buck Bunny', 'Movie', 100000 + i * 10, 100005 + i * 10, 5 FROM n;
             INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
               (9223372036854775807, 'live', '9a3f0c52', 'alice', 'c41d77aa', 'Big Buck Bunny', 'Movie', 1, 2, 1), (-5, 'live', '9a3f0c52', 'alice', 'c41d77aa', 'Big Buck Bunny', 'Movie', 1, 2, 1),
               (-9223372036854775808, 'live', '9a3f0c52', 'alice', 'c41d77aa', 'Big Buck Bunny', 'Movie', 1, 2, 1);",
        )
        .unwrap();
        update(&mut c).unwrap();
        assert_eq!(without_a_server(&c, 1).unwrap(), vec![]);
        assert_eq!(all(&c, "SELECT CAST(COUNT(*) AS TEXT) FROM playbacks WHERE user_id = '1:9a3f0c52' AND item_id = '1:c41d77aa'"), ["45004"], "the one from before, 45,000 spread out, and the lowest and highest numbers a play can have");
    }

    /// A stretch of plays is gone straight to, however far into the table it is: found by a walk from the first play,
    /// every stretch cost all the ones before it, and four million plays took five minutes where they take twenty
    /// seconds. Counted in SQLite's own steps, never in time.
    #[test]
    fn a_stretch_of_plays_far_into_the_table_costs_what_the_first_one_does() {
        use crate::db::rusqlite::StatementStatus;
        let c = before();
        c.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60000)
             INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
             SELECT 1000 + i, 'live', '9a3f0c52', 'alice', 'c41d77aa', 'Big Buck Bunny', 'Movie', 100000 + i * 10, 100005 + i * 10, 5 FROM n;",
        )
        .unwrap();
        let steps = |sql: &str, from: i64, second: i64| -> i64 {
            let mut stmt = c.prepare(sql).unwrap();
            let mut rows = stmt.query(params![from, second]).unwrap();
            while rows.next().unwrap().is_some() {}
            drop(rows);
            i64::from(stmt.get_status(StatementStatus::VmStep))
        };
        let (near, far) = (steps(STRETCH_END, 1001, 5000), steps(STRETCH_END, 55_001, 5000));
        assert!(far < near * 2, "finding where a stretch ends took {far} steps far in and {near} at the start");
        let rewrite = stretch_sql(&id_columns("playbacks").iter().map(|col| in_front(1, col)).collect::<Vec<_>>());
        let (near, far) = (steps(&rewrite, 1001, 6000), steps(&rewrite, 55_001, 60_000));
        assert!(far < near * 2, "rewriting a stretch took {far} steps far in and {near} at the start");
        assert_eq!(all(&c, "SELECT CAST(COUNT(*) AS TEXT) FROM playbacks WHERE user_id = '1:9a3f0c52' AND id BETWEEN 1001 AND 60000"), ["10000"], "and it rewrote its own plays alone");
    }

    /// The update's last look at the plays asks their indexes and never walks the table: on a hard disk that walk is
    /// the whole history read once more. It still finds a play left behind, whichever way its id is wrong.
    #[test]
    fn the_last_look_at_the_plays_asks_their_indexes() {
        let mut c = before();
        update(&mut c).unwrap();
        for column in PLAYS_OUTSIDE {
            let plan: Vec<String> = c.prepare(&format!("EXPLAIN QUERY PLAN {}", plays_outside_sql(column))).unwrap().query_map(params!["1:", "1;"], |r| r.get::<_, String>(3)).unwrap().map(Result::unwrap).collect();
            let searches: Vec<&String> = plan.iter().filter(|line| line.contains("playbacks")).collect();
            assert!(searches.len() == 2 && searches.iter().all(|line| line.starts_with("SEARCH") && line.contains("COVERING INDEX")), "{column}: {plan:?}");
        }
        assert_eq!(plays_outside(&c, 1).unwrap(), None);
        let play = "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s)";
        for (user, item, series, found) in [
            ("9a3f0c52", "1:c41d77aa", "NULL", Some("user_id")),
            ("1:9a3f0c52", "c41d77aa", "NULL", Some("item_id")),
            ("1:9a3f0c52", "1:c41d77aa", "'5e01'", Some("series_id")),
            ("2:9a3f0c52", "1:c41d77aa", "NULL", Some("user_id")),
            ("1:9a3f0c52", "plex:12", "NULL", Some("item_id")),
            ("1:9a3f0c52", "1:c41d77aa", "''", None),
            ("1:9a3f0c52", "1:plex:12", "'1:plex:9'", None),
            ("1:9a3f0c52", "0:c41d77aa", "NULL", Some("item_id")),
            ("1:9a3f0c52", "11:c41d77aa", "NULL", Some("item_id")),
        ] {
            c.execute_batch(&format!("SAVEPOINT one; {play} VALUES ('live', '{user}', 'alice', '{item}', 'Big Buck Bunny', 'Movie', {series}, 1, 2, 1);")).unwrap();
            assert_eq!(plays_outside(&c, 1).unwrap(), found, "{user} {item} {series}");
            c.execute_batch("ROLLBACK TO one; RELEASE one;").unwrap();
        }
    }

    /// Every text column there is holds an id, holds one inside a longer string, or is listed here as holding none: a
    /// column added tomorrow has to be put in one of the three, or its ids would be the ones without a server.
    #[test]
    fn every_text_column_is_known_to_hold_an_id_or_not() {
        const NO_ID: &[(&str, &str)] = &[
            ("api_keys", "token_hash name last_used_ip permissions ip_allow ip_deny"),
            ("appearance", "finui_preset"),
            ("audit", "kind user_name ip outcome"),
            ("capacity_findings", "key kind title evidence fingerprint"),
            ("devices", "device_id device_name client app_version last_ip last_user_name"),
            ("grabs", "event media_type title source quality indexer protocol client download_id"),
            ("health_dismissed", "fingerprint note by"),
            ("health_findings", "kind title fingerprint"),
            ("home_addresses", "ip source"),
            ("collections", "name"),
            ("ip_locations", "ip country_code country region city timezone"),
            ("item_external", "source value"),
            ("item_people", "kind name role image_tag"),
            ("items", "tags type name series_name album album_artist premiere_date official_rating genres overview image_tag backdrop_tag container path video_codec video_range audio_codec provider_ids studios audio_languages subtitle_languages original_title original_language"),
            ("key_templates", "name permissions"),
            ("libraries", "name collection_type image_tag"),
            ("notify_deliveries", "state error"),
            ("notify_events", "kind severity user_name title body data private"),
            ("notify_targets", "kind name url secret topic events min_severity last_error options"),
            ("playback_events", "kind detail"),
            ("playbacks", "source user_name item_name item_type series_name client device_name device_id app_version remote_ip play_method container video_codec video_range audio_codec audio_language subtitle_codec subtitle_language transcode"),
            ("public_profiles", "token display_name sections"),
            ("rec_blocks", "label"),
            ("rec_features", "label"),
            ("rec_preferences", "label"),
            ("rec_scores", "domain"),
            ("requests", "media_type imdb_id title seasons seerr_user_name jellyfin_username"),
            ("security_alerts", "kind severity user_name details resolved_by note"),
            ("server_events", "name overview short_overview type severity remote_ip"),
            ("servers", "jellyfin_id name custom_name version"),
            ("services", "kind name url username secret version last_error"),
            ("sessions", "token_hash user_name ip user_agent"),
            ("settings", "key value"),
            ("task_runs", "task state message error"),
            ("upcoming", "kind release day series_title title finale imdb_id"),
            ("user_permissions", "permissions"),
            ("users", "name image_tag access_hides visible_for"),
            ("watchlist", "kind tmdb_id tvdb_id imdb_id title"),
        ];
        let c = crate::db::test_conn();
        let mut unknown = vec![];
        let mut seen = std::collections::HashSet::new();
        for table in all(&c, "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name") {
            for column in all(&c, &format!("SELECT name FROM pragma_table_xinfo('{table}') WHERE upper(type) = 'TEXT'")) {
                let id = id_columns(&table).contains(&column.as_str());
                let part = PARTS.contains(&(table.as_str(), column.as_str()));
                let none = NO_ID.iter().any(|(t, cols)| *t == table && cols.split(' ').any(|c| c == column));
                if [id, part, none].iter().filter(|x| **x).count() != 1 {
                    unknown.push(format!("{table}.{column}"));
                }
                seen.insert((table.clone(), column));
            }
        }
        assert_eq!(unknown, Vec::<String>::new(), "say for each whether it holds an id (ID_COLUMNS), one inside a string (PARTS) or none (here)");
        for (table, column) in ID_COLUMNS.iter().flat_map(|(t, cols)| cols.iter().map(move |c| (*t, *c))).chain(PARTS.iter().copied()) {
            assert!(seen.contains(&(table.to_string(), column.to_string())), "{table}.{column} is listed and is no text column of the schema");
        }
    }
}
