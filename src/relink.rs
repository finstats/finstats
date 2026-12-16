//! Re-attaching history to items that changed identity.
//!
//! Jellyfin derives an item's id from its path, so renaming a file or folder makes a "new"
//! item and leaves every earlier play pointing at an id that no longer exists. Those plays
//! also keep whatever name the item had at the time, often the raw folder name
//! (`Title (2010) [tmdbid-37799] [imdbid-tt1285016]`) from before metadata was fetched.
//!
//! After each library sync, orphaned plays are matched to the item that is there now:
//! by provider id when the old name carries one, otherwise by cleaned name (and year).
//! A match must be unambiguous; titles that were simply deleted stay as they are.

use anyhow::Result;

use std::collections::HashMap;

use crate::db::rusqlite::{Connection, OptionalExtension, params};

/// What a raw Jellyfin folder/file name tells us once the decorations are peeled off.
#[derive(Debug, Default, PartialEq)]
pub struct ParsedName {
    /// Without `[…id-…]` tags, but still with a trailing `(year)`.
    pub without_tags: String,
    /// Without tags and without the trailing `(year)`.
    pub title: String,
    pub year: Option<i64>,
    /// (json key in `provider_ids`, value), e.g. ("Tmdb", "37799").
    pub provider_ids: Vec<(&'static str, String)>,
}

pub fn parse_name(raw: &str) -> ParsedName {
    let mut out = ParsedName::default();
    let mut rest = String::new();
    let mut tail = raw;
    // Pull out every [key-value] / [key=value] tag Jellyfin understands.
    while let Some(open) = tail.find('[') {
        let Some(close) = tail[open..].find(']').map(|i| open + i) else { break };
        let inner = &tail[open + 1..close];
        let tag = inner.split_once(['-', '=']).and_then(|(k, v)| {
            let key = match k.trim().to_ascii_lowercase().as_str() {
                "tmdbid" | "tmdb" => "Tmdb",
                "imdbid" | "imdb" => "Imdb",
                "tvdbid" | "tvdb" => "Tvdb",
                _ => return None,
            };
            let v = v.trim();
            (!v.is_empty()).then(|| (key, v.to_string()))
        });
        rest.push_str(&tail[..open]);
        match tag {
            Some(t) => out.provider_ids.push(t),
            None => rest.push_str(&tail[open..=close]), // some other bracket; part of the title
        }
        tail = &tail[close + 1..];
    }
    rest.push_str(tail);
    out.without_tags = rest.split_whitespace().collect::<Vec<_>>().join(" ");

    out.title = out.without_tags.clone();
    if let Some(open) = out.without_tags.rfind('(') {
        let inside = out.without_tags[open + 1..].trim_end().trim_end_matches(')');
        if out.without_tags.trim_end().ends_with(')')
            && inside.len() == 4
            && let Ok(y) = inside.parse::<i64>()
            && (1870..=2200).contains(&y)
        {
            out.year = Some(y);
            out.title = out.without_tags[..open].trim_end().to_string();
        }
    }
    out
}

/// A name as two catalogues are compared: without provider tags or a year written into it, folded like search folds
/// it (case, accents, punctuation: a hyphen and a dash are one), and without a leading article.
pub fn title_key(name: &str) -> String {
    let folded = crate::fuzzy::normalize(&parse_name(name).title);
    ["the ", "a ", "an "].iter().find_map(|a| folded.strip_prefix(a)).map(str::to_string).unwrap_or(folded)
}

/// Of the titles a name can mean, the one: the only one within a year of `year` (catalogues disagree by a year about
/// when a film came out) or, of several, the only one of that very year. Without a year, the only one there is.
fn pick(mut hits: Vec<(String, Option<i64>)>, year: Option<i64>) -> Option<String> {
    hits.sort();
    hits.dedup();
    let near: Vec<&(String, Option<i64>)> = hits.iter().filter(|(_, y)| match (year, y) { (Some(a), Some(b)) => a.abs_diff(*b) <= 1, _ => true }).collect();
    match near.as_slice() {
        [(id, _)] => Some(id.clone()),
        [] => None,
        _ => match near.iter().filter(|(_, y)| year.is_some() && *y == year).collect::<Vec<_>>().as_slice() {
            [(id, _)] => Some(id.clone()),
            _ => None,
        },
    }
}

/// Every live title of a type, read once per re-link the first time an orphan of that type is looked up, so that each
/// orphan is a few look-ups in memory and never a search of the library: by provider id, by name or original title as
/// written, and by `title_key`.
#[derive(Default)]
struct Keys {
    by_type: HashMap<String, Titles>,
    /// How many times a type's titles were read from the library: once for each type looked in, whatever was looked for.
    reads: usize,
}

/// Titles (id, year) by `title_key`.
type ByKey = HashMap<String, Vec<(String, Option<i64>)>>;

/// One type's live titles, found every way `find_current` looks.
#[derive(Default)]
struct Titles {
    /// Ids by (provider, id there), for the providers `parse_name` reads from a name. Only an id written as text, as
    /// Jellyfin writes them.
    by_provider: HashMap<(&'static str, String), Vec<String>>,
    /// (id, year) by name and by original title, folded as SQLite's `NOCASE` folds them: ASCII letters only.
    by_name: ByKey,
    by_key: ByKey,
}

impl Keys {
    fn of(&mut self, conn: &Connection, item_type: &str) -> Result<&Titles> {
        if !self.by_type.contains_key(item_type) {
            self.reads += 1;
            let mut titles = Titles::default();
            let mut stmt = conn.prepare_cached("SELECT id, name, original_title, production_year, provider_ids FROM items WHERE removed = 0 AND type = ?1")?;
            let mut rows = stmt.query([item_type])?;
            while let Some(r) = rows.next()? {
                let (id, name, original, year, providers): (String, String, Option<String>, Option<i64>, Option<String>) =
                    (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
                if let Some(Ok(serde_json::Value::Object(ids))) = providers.as_deref().map(serde_json::from_str::<serde_json::Value>) {
                    for key in ["Tmdb", "Imdb", "Tvdb"] {
                        if let Some(value) = ids.get(key).and_then(|v| v.as_str()) {
                            titles.by_provider.entry((key, value.to_string())).or_default().push(id.clone());
                        }
                    }
                }
                for written in std::iter::once(&name).chain(original.as_ref()) {
                    titles.by_name.entry(written.to_ascii_lowercase()).or_default().push((id.clone(), year));
                    let key = title_key(written);
                    if !key.is_empty() {
                        titles.by_key.entry(key).or_default().push((id.clone(), year));
                    }
                }
            }
            self.by_type.insert(item_type.to_string(), titles);
        }
        Ok(&self.by_type[item_type])
    }
}

/// The one live item of `item_type` this name can only mean, if there is exactly one: by provider id when the name
/// carries one, then by the name as written (Jellyfin's or the original-language one it keeps beside it), and last by
/// the name cleaned of what two catalogues write differently.
fn find_current(conn: &Connection, keys: &mut Keys, item_type: &str, raw_name: &str, known_year: Option<i64>) -> Result<Option<String>> {
    let parsed = parse_name(raw_name);
    let titles = keys.of(conn, item_type)?;
    for (key, value) in &parsed.provider_ids {
        if let Some([id]) = titles.by_provider.get(&(*key, value.clone())).map(Vec::as_slice) {
            return Ok(Some(id.clone()));
        }
    }
    // A year, when we have one, must agree within one: remakes share titles.
    let year = parsed.year.or(known_year);
    for name in [&parsed.title, &parsed.without_tags] {
        if name.is_empty() {
            continue;
        }
        if let Some(id) = pick(titles.by_name.get(&name.to_ascii_lowercase()).cloned().unwrap_or_default(), year) {
            return Ok(Some(id));
        }
    }
    let key = title_key(&parsed.title);
    if key.is_empty() {
        return Ok(None);
    }
    Ok(pick(titles.by_key.get(&key).cloned().unwrap_or_default(), year))
}

#[derive(Debug, Default)]
pub struct Relinked {
    pub titles: usize,
    pub episodes: usize,
    pub names_cleaned: usize,
    /// How many times the library's titles of one type were read to look orphans up in: once for each type with an
    /// orphan to look for, however many orphans there are ("Relink" 12).
    pub library_reads: usize,
    /// Plays that re-linking turned into duplicates of plays already here, and so were taken out.
    pub duplicates_removed: usize,
    /// The titles plays were moved onto, each once. Moved plays keep their times, so nothing that looks for recent
    /// plays finds them: whoever asked for the re-link regroups these.
    pub moved_to: Vec<String>,
}

/// Every title plays point at that the library no longer has, stepping from one title to the next through the title
/// index (`idx_pb_item`): one lookup per title rather than a read of every play, because this runs at every start and
/// after every library read and nearly always finds nothing.
pub(crate) const ORPHANS_SQL: &str = "WITH RECURSIVE t(id) AS (
        SELECT (SELECT MIN(item_id) FROM playbacks)
        UNION ALL
        SELECT (SELECT MIN(item_id) FROM playbacks WHERE item_id > t.id) FROM t WHERE t.id IS NOT NULL)
    SELECT id FROM t WHERE id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM items live WHERE live.id = t.id AND live.removed = 0)";

/// What an id an import made up for a title of somebody else's server begins with: `plex:<rating key>` (`tautulli.rs`).
/// A key is only a counter, so a library built again gives it to another title while the history keeps the first: a
/// second title met under a key has the id `plex:<rating key>:<mark>` ([`title_mark`]).
pub(crate) const STAND_IN: &str = "plex:";

/// Which title a play under a made-up id is of, in a few characters: a film by its name and year, an episode by its show
/// and numbers (a guide renames episodes), or by its own name where it has no numbers.
pub(crate) fn title_mark(item_type: &str, item_name: &str, series_name: Option<&str>, season: Option<i64>, episode: Option<i64>) -> String {
    use sha2::{Digest, Sha256};
    let fold = |name: &str| parse_name(name).without_tags.to_lowercase();
    let show = || fold(series_name.unwrap_or_default());
    let of = match (item_type, season, episode) {
        ("Episode", Some(s), Some(e)) if series_name.is_some() => format!("episode\n{}\n{s}\n{e}", show()),
        ("Episode", ..) => format!("episode\n{}\n{season:?}\n{episode:?}\n{}", show(), fold(item_name)),
        _ => format!("film\n{}", fold(item_name)),
    };
    hex::encode(&Sha256::digest(of.as_bytes())[..6])
}

/// The key's own part of a made-up id: `plex:12` of `plex:12:0f3a…`. `None` for an id that is not one.
pub(crate) fn stand_in_key(id: &str) -> Option<&str> {
    // Kept, it has its server in front (`1:plex:12:0f3a…`), and its key has it too (`1:plex:12`).
    let server = id.len() - crate::ids::bare(id).len();
    let rest = id[server..].strip_prefix(STAND_IN)?;
    Some(&id[..server + STAND_IN.len() + rest.find(':').unwrap_or(rest.len())])
}

/// Whether an id is one an import made up, with or without its server in front.
pub(crate) fn is_stand_in(id: &str) -> bool {
    crate::ids::bare(id).starts_with(STAND_IN)
}

/// The plays something is done to: every play of an id, or the ones named.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Plays {
    Of(String),
    Rows(Vec<i64>),
}

impl Plays {
    /// Which rows of `playbacks` they are, as a condition on `?2`, which is [`Plays::arg`]. Each is an index lookup.
    pub(crate) fn cond(&self) -> &'static str {
        match self {
            Plays::Of(_) => "playbacks.item_id = ?2",
            Plays::Rows(_) => "playbacks.id IN (SELECT value FROM json_each(?2))",
        }
    }

    pub(crate) fn arg(&self) -> Result<String> {
        Ok(match self {
            Plays::Of(id) => id.clone(),
            Plays::Rows(ids) => serde_json::to_string(ids)?,
        })
    }
}

/// One title under a made-up id, told apart from any other that shares its key.
#[derive(Debug, Clone)]
pub(crate) struct StandIn {
    /// What it goes by: the id its plays have, or `plex:<key>:<mark>` where another title's plays have that id too.
    pub id: String,
    pub mark: String,
    /// Whether it is the first title the key had, under the key alone: a choice that names only the key is this one's.
    pub first: bool,
    pub plays: Plays,
    item_type: String,
    name: String,
    series_name: Option<String>,
    season: Option<i64>,
    episode: Option<i64>,
}

/// The titles under those of `ids` an import made up, each with its own plays, trash included: one key may have been two
/// titles ([`STAND_IN`]), and everything that moves or lists plays by their title must tell them apart.
pub(crate) fn stand_ins(conn: &Connection, ids: &[String]) -> Result<Vec<StandIn>> {
    let ids: Vec<&String> = ids.iter().filter(|id| is_stand_in(id)).collect();
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut stmt = conn.prepare(
        "SELECT p.id, p.item_id, p.source, p.item_type, p.item_name, p.series_name, p.season_number, p.episode_number
         FROM playbacks p WHERE p.item_id IN (SELECT value FROM json_each(?1)) ORDER BY p.item_id, p.ended_at, p.id",
    )?;
    let mut rows = stmt.query([serde_json::to_string(&ids)?])?;
    // Each id's titles in the order their plays came, with where each is in the list.
    let mut found: Vec<(String, StandIn, Vec<i64>)> = vec![];
    let mut at: HashMap<(String, String), usize> = HashMap::new();
    let mut titles_of: HashMap<String, usize> = HashMap::new();
    while let Some(r) = rows.next()? {
        let (row, item_id, source): (i64, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let (item_type, name, series_name, season, episode): (String, String, Option<String>, Option<i64>, Option<i64>) = (r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?);
        let mut mark = title_mark(&item_type, &name, series_name.as_deref(), season, episode);
        // Only Tautulli's plays are Plex's to name: one of another source here is of the title its neighbours are.
        if source != crate::tautulli::SOURCE && let Some((_, first, _)) = found.last().filter(|(id, ..)| *id == item_id) {
            mark = first.mark.clone();
        }
        let key = (item_id.clone(), mark.clone());
        if let Some(&i) = at.get(&key) {
            found[i].2.push(row);
            continue;
        }
        at.insert(key, found.len());
        let titles = titles_of.entry(item_id.clone()).or_default();
        *titles += 1;
        let first = *titles == 1 && stand_in_key(&item_id) == Some(item_id.as_str());
        found.push((item_id.clone(), StandIn { id: item_id, mark, first, plays: Plays::Rows(vec![]), item_type, name, series_name, season, episode }, vec![row]));
    }
    let mut out: Vec<StandIn> = vec![];
    let mut by_id: HashMap<String, usize> = HashMap::new();
    for (item_id, mut title, rows) in found {
        let own = format!("{}:{}", stand_in_key(&item_id).unwrap_or(&item_id), title.mark);
        if titles_of[&item_id] > 1 || titles_of.contains_key(&own) {
            title.id = own;
            title.plays = Plays::Rows(rows);
        } else {
            title.plays = Plays::Of(item_id);
        }
        // The same title under the key alone and under an id of its own is one title.
        let same = by_id.get(&title.id).map(|&i: &usize| &mut out[i]);
        match (same, &title.plays) {
            (Some(StandIn { first, plays: Plays::Rows(all), .. }), Plays::Rows(more)) => {
                *first |= title.first;
                all.extend(more);
            }
            _ => {
                by_id.insert(title.id.clone(), out.len());
                out.push(title);
            }
        }
    }
    Ok(out)
}

/// The id the import writes a play of this title under, `base` being the one its key alone makes: that one, unless the
/// history's plays under it are another title's. A title that has an id of its own already keeps it.
pub(crate) fn stand_in_id(conn: &Connection, base: String, mark: &str) -> Result<String> {
    let own = format!("{base}:{mark}");
    if conn.prepare_cached("SELECT 1 FROM playbacks WHERE item_id = ?1")?.exists([&own])? {
        return Ok(own);
    }
    let first: Option<String> = conn
        .prepare_cached("SELECT item_type, item_name, series_name, season_number, episode_number FROM playbacks WHERE item_id = ?1 ORDER BY ended_at, id LIMIT 1")?
        .query_row([&base], |r| {
            Ok(title_mark(&r.get::<_, String>(0)?, &r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?.as_deref(), r.get(3)?, r.get(4)?))
        })
        .optional()?;
    Ok(if first.is_none_or(|m| m == mark) { base } else { own })
}

/// How long the plays of a library that went missing from Jellyfin's list wait before they are moved onto another
/// library's copy of their title: one list that left a library out (a bad answer, or an administrator taking it out and
/// putting it back) moved them at once, and they stayed moved when it came back with the same ids. A library still gone
/// after this long is gone.
const LIBRARY_GONE_WAIT_S: i64 = 2 * 86_400;

/// `merge_window_s` is asked for rather than read here so that a caller cannot forget it: the one
/// thing that rewrites `item_id` is the one thing that can turn an imported play into a duplicate
/// of a play already here, and the rule has to be re-applied where the ids move.
pub fn relink_orphans(conn: &Connection, merge_window_s: i64) -> Result<Relinked> {
    let mut done = Relinked::default();
    let mut orphaned: Vec<String> = conn.prepare(ORPHANS_SQL)?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    // A title whose whole library went missing only lately waits ([`LIBRARY_GONE_WAIT_S`]).
    let lately = crate::db::now() - LIBRARY_GONE_WAIT_S;
    let mut waits = conn.prepare_cached("SELECT 1 FROM items i JOIN libraries l ON l.id = i.library_id WHERE i.id = ?1 AND l.removed = 1 AND l.updated_at > ?2")?;
    let mut keep = Vec::with_capacity(orphaned.len());
    for id in orphaned.drain(..) {
        if !waits.exists(params![id, lately])? {
            keep.push(id);
        }
    }
    let orphaned = keep;
    if orphaned.is_empty() {
        return Ok(done);
    }
    // Titles under a made-up id come apart by what they are; every other id is one title.
    let stand_ins = stand_ins(conn, &orphaned)?;
    let orphaned: Vec<String> = orphaned.into_iter().filter(|id| !is_stand_in(id)).collect();
    // Only the plays of those titles are read from here on, through the title index.
    let orphaned = serde_json::to_string(&orphaned)?;
    let mut keys = Keys::default();
    const ORPHAN: &str = "p.item_id IN (SELECT value FROM json_each(?1))";

    // ---- films and other stand-alone titles
    type Orphan<'a> = (Plays, String, String, Option<i64>, Option<String>, Option<String>, Option<&'a StandIn>);
    let mut orphans: Vec<Orphan> = conn
        .prepare(&format!(
            "SELECT p.item_id, p.item_type, COALESCE(MAX(old.name), MAX(p.item_name)), MAX(old.production_year), MAX(old.album), MAX(old.album_artist)
             FROM playbacks p LEFT JOIN items old ON old.id = p.item_id
             WHERE p.item_type IN ('Movie', 'Video', 'MusicVideo', 'Audio') AND {ORPHAN} GROUP BY p.item_id"
        ))?
        .query_map([&orphaned], |r| Ok((Plays::Of(r.get(0)?), r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, None)))?
        .collect::<Result<_, _>>()?;
    orphans.extend(stand_ins.iter().filter(|s| s.item_type != "Episode").map(|s| (s.plays.clone(), s.item_type.clone(), s.name.clone(), None, None, None, Some(s))));
    let chosen = |plays: &Plays, title: Option<&StandIn>| match (title, plays) {
        (Some(s), _) => crate::locate::located_title(conn, s),
        (None, Plays::Of(id)) => crate::locate::located(conn, id),
        (None, Plays::Rows(_)) => Ok(None),
    };
    for (plays, item_type, name, year, album, artist, title) in orphans {
        // The owner said where this one is (`locate`): that, before any rule.
        if let Some(to) = chosen(&plays, title)? {
            let (n, dropped) = crate::locate::move_onto(conn, merge_window_s, &plays, &to)?;
            (done.titles, done.duplicates_removed) = (done.titles + n, done.duplicates_removed + dropped);
            done.moved_to.push(to);
            continue;
        }
        let found = find_current(conn, &mut keys, &item_type, &name, year)?;
        // A track is known by a name half the albums there are share ("Intro"): it is the same track only on the same album
        // by the same artist, where both are known.
        let found = match found {
            Some(id) if item_type == "Audio" => {
                let (to_album, to_artist): (Option<String>, Option<String>) = conn.query_row("SELECT album, album_artist FROM items WHERE id = ?1", [&id], |r| Ok((r.get(0)?, r.get(1)?)))?;
                let agree = |a: &Option<String>, b: &Option<String>| match (a, b) {
                    (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                    _ => true,
                };
                (agree(&album, &to_album) && agree(&artist, &to_artist)).then_some(id)
            }
            other => other,
        };
        if let Some(new_id) = found {
            let (n, dropped) = move_plays(conn, merge_window_s, &new_id, || {
                Ok(conn.execute(
                    &format!(
                        "UPDATE playbacks SET item_id = ?1,
                            item_name  = (SELECT name FROM items WHERE id = ?1),
                            library_id = (SELECT library_id FROM items WHERE id = ?1),
                            runtime_s  = COALESCE((SELECT runtime_s FROM items WHERE id = ?1), runtime_s)
                         WHERE {}",
                        plays.cond()
                    ),
                    params![new_id, plays.arg()?],
                )?)
            })?;
            done.titles += n;
            done.duplicates_removed += dropped;
            done.moved_to.push(new_id);
        } else {
            // Gone for good, but it can at least be called by its name.
            let cleaned = parse_name(&name).without_tags;
            if !cleaned.is_empty() && cleaned != name {
                done.names_cleaned += conn.execute(&format!("UPDATE playbacks SET item_name = ?1 WHERE {} AND item_name = ?3", plays.cond()), params![cleaned, plays.arg()?, name])?;
            }
        }
    }

    // ---- episodes: find the series as it is now, then the same season/episode number in it
    // Everything is read from one play of it, the latest that knows the most (SQLite takes the other columns from the row
    // a lone MAX() found): the greatest of each on its own made a season and an episode number no play ever had.
    type EpisodeOrphan<'a> = (Plays, Option<String>, Option<String>, Option<i64>, Option<i64>, Option<i64>, Option<&'a StandIn>);
    let mut orphans: Vec<EpisodeOrphan> = conn
        .prepare(&format!(
            "SELECT p.item_id, p.series_id, COALESCE(olds.name, p.series_name), olds.production_year,
                    COALESCE(p.season_number, olde.parent_index_number), COALESCE(p.episode_number, olde.index_number),
                    MAX(((COALESCE(p.season_number, olde.parent_index_number) IS NOT NULL AND COALESCE(p.episode_number, olde.index_number) IS NOT NULL) * 2
                         + (COALESCE(p.series_id, p.series_name) IS NOT NULL)) * (1 << 40) + p.ended_at)
             FROM playbacks p LEFT JOIN items olde ON olde.id = p.item_id LEFT JOIN items olds ON olds.id = p.series_id
             WHERE p.item_type = 'Episode' AND {ORPHAN} GROUP BY p.item_id"
        ))?
        .query_map([&orphaned], |r| Ok((Plays::Of(r.get(0)?), r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, None)))?
        .collect::<Result<_, _>>()?;
    orphans.extend(stand_ins.iter().filter(|s| s.item_type == "Episode").map(|s| (s.plays.clone(), None, s.series_name.clone(), None, s.season, s.episode, Some(s))));
    for (plays, series_id, series_name, year, season, episode, title) in orphans {
        if let Some(to) = chosen(&plays, title)? {
            let (n, dropped) = crate::locate::move_onto(conn, merge_window_s, &plays, &to)?;
            (done.episodes, done.duplicates_removed) = (done.episodes + n, done.duplicates_removed + dropped);
            done.moved_to.push(to);
            continue;
        }
        let (Some(season), Some(episode)) = (season, episode) else { continue };
        let series_alive: Option<String> = match &series_id {
            Some(id) => conn.query_row("SELECT id FROM items WHERE id = ?1 AND removed = 0", [id], |r| r.get(0)).optional()?,
            None => None,
        };
        let series_now = match (series_alive, series_name) {
            (Some(id), _) => Some(id),
            (None, Some(name)) => find_current(conn, &mut keys, "Series", &name, year)?,
            _ => None,
        };
        let Some(series_now) = series_now else { continue };
        let hits: Vec<String> = conn
            .prepare_cached("SELECT id FROM items WHERE removed = 0 AND type = 'Episode' AND series_id = ?1 AND parent_index_number = ?2 AND index_number = ?3 LIMIT 2")?
            .query_map(params![series_now, season, episode], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        if let [new_id] = hits.as_slice() {
            let (n, dropped) = move_plays(conn, merge_window_s, new_id, || {
                Ok(conn.execute(
                    &format!(
                        "UPDATE playbacks SET item_id = ?1, series_id = ?3,
                            season_id   = (SELECT season_id FROM items WHERE id = ?1),
                            item_name   = (SELECT name FROM items WHERE id = ?1),
                            series_name = (SELECT name FROM items WHERE id = ?3),
                            library_id  = (SELECT library_id FROM items WHERE id = ?1),
                            season_number = ?4, episode_number = ?5,
                            runtime_s   = COALESCE((SELECT runtime_s FROM items WHERE id = ?1), runtime_s)
                         WHERE {}",
                        plays.cond()
                    ),
                    params![new_id, plays.arg()?, series_now, season, episode],
                )?)
            })?;
            done.episodes += n;
            done.duplicates_removed += dropped;
            done.moved_to.push(new_id.clone());
        }
    }

    done.moved_to.sort();
    done.moved_to.dedup();
    done.library_reads = keys.reads;
    if done.titles + done.episodes + done.names_cleaned > 0 {
        tracing::info!("re-linked {} title plays and {} episode plays to renamed items; cleaned {} names", done.titles, done.episodes, done.names_cleaned);
    }
    if done.duplicates_removed > 0 {
        tracing::info!("removed {} imported plays that re-linking had turned into duplicates of plays already here", done.duplicates_removed);
    }
    Ok(done)
}

/// Point one title's orphaned plays at `to`, and re-apply the rule for a play already here to `to`'s plays: the
/// check that would have caught a duplicate ran before the id moved, and only where plays landed can one have
/// appeared. One write, so a start killed between the two cannot leave a duplicate behind that no later pass would
/// look for, since once moved, nothing is orphaned any more. A savepoint, because an import or a restore calls this inside
/// its own transaction. Answers (plays moved, duplicates removed).
pub(crate) fn move_plays(conn: &Connection, merge_window_s: i64, to: &str, update: impl FnOnce() -> Result<usize>) -> Result<(usize, usize)> {
    conn.execute_batch("SAVEPOINT relink")?;
    let done = update().and_then(|moved| Ok((moved, crate::playback::drop_relinked_duplicates(conn, merge_window_s, to)?)));
    match done {
        Ok(v) => {
            conn.execute_batch("RELEASE relink")?;
            Ok(v)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK TO relink; RELEASE relink");
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peels_provider_tags_and_year() {
        let p = parse_name("Big Buck Bunny (2008) [tmdbid-10378] [imdbid-tt1254207]");
        assert_eq!(p.without_tags, "Big Buck Bunny (2008)");
        assert_eq!(p.title, "Big Buck Bunny");
        assert_eq!(p.year, Some(2008));
        assert_eq!(p.provider_ids, vec![("Tmdb", "10378".to_string()), ("Imdb", "tt1254207".to_string())]);
    }

    #[test]
    fn leaves_ordinary_names_alone() {
        let p = parse_name("Blade Runner 2049");
        assert_eq!((p.title.as_str(), p.year, p.provider_ids.len()), ("Blade Runner 2049", None, 0));
        // Brackets that are not provider tags belong to the title; "(1)" is not a year.
        let p = parse_name("Some Show [Director's Cut] (1)");
        assert_eq!(p.title, "Some Show [Director's Cut] (1)");
        assert_eq!(parse_name("Show [tvdbid=12345]").provider_ids, vec![("Tvdb", "12345".to_string())]);
    }

    #[test]
    fn relinks_by_provider_id_then_name_and_never_guesses() {
        let conn = migrated();
        conn.execute_batch(
            "INSERT INTO items(id, type, name, production_year, provider_ids, library_id, updated_at) VALUES
                ('new1', 'Movie', 'Big Buck Bunny', 2008, '{\"Tmdb\":\"10378\"}', 'lib', 1),
                ('remakeA', 'Movie', 'Twins', 1988, NULL, 'lib', 1), ('remakeB', 'Movie', 'Twins', 2024, NULL, 'lib', 1),
                ('s-new', 'Series', 'Test Show', 2020, NULL, 'lib', 1);
             INSERT INTO items(id, type, name, series_id, parent_index_number, index_number, library_id, updated_at) VALUES ('e-new', 'Episode', 'Pilot', 's-new', 1, 1, 'lib', 1);
             INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
                (1, 'live', 'u', 'u', 'old1', 'Big Buck Bunny (2008) [tmdbid-10378] [imdbid-tt1254207]', 'Movie', 0, 10, 10),
                (2, 'live', 'u', 'u', 'old2', 'Twins', 'Movie', 100, 110, 10),
                (3, 'live', 'u', 'u', 'old3', 'Deleted Film (1999) [tmdbid-1]', 'Movie', 200, 210, 10);
             INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, series_id, series_name, season_number, episode_number, started_at, ended_at, duration_s)
                VALUES (4, 'live', 'u', 'u', 'e-old', 'Episode 1', 'Episode', 's-old', 'Test Show', 1, 1, 300, 310, 10);",
        )
        .unwrap();
        // Every row here is one FinStats recorded itself, so none of them can be a duplicate of
        // another tracker's, so re-linking them takes nothing away.
        let r = relink_orphans(&conn, 600).unwrap();
        assert_eq!((r.titles, r.episodes, r.names_cleaned, r.duplicates_removed), (1, 1, 1, 0));
        let get = |old: &str| -> (String, String) { conn.query_row("SELECT item_id, item_name FROM playbacks WHERE id = ?1", [old], |r| Ok((r.get(0)?, r.get(1)?))).unwrap() };
        assert_eq!(get("1"), ("new1".into(), "Big Buck Bunny".into()));
        assert_eq!(get("2").0, "old2", "two films called Twins and no year: ambiguous, leave it");
        assert_eq!(get("3"), ("old3".into(), "Deleted Film (1999)".into()));
        assert_eq!(get("4"), ("e-new".into(), "Pilot".into()));
    }

    fn migrated() -> Connection {
        crate::db::test_conn()
    }

    /// Where the plays of `old` point after a re-link.
    fn now_at(c: &Connection, old_name: &str) -> String {
        c.query_row("SELECT item_id FROM playbacks WHERE item_name = ?1 OR series_name = ?1", [old_name], |r| r.get(0)).unwrap()
    }

    fn orphan_film(c: &Connection, name: &str) {
        c.execute("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES ('jellystat', 'u', 'u', ?1, ?2, 'Movie', 0, 10, 10)",
            params![format!("gone-{name}"), name]).unwrap();
    }

    fn orphan_episode(c: &Connection, show: &str, season: i64, episode: i64) {
        c.execute("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, series_name, season_number, episode_number, started_at, ended_at, duration_s)
                   VALUES ('jellystat', 'u', 'u', ?1, 'An episode', 'Episode', ?2, ?3, ?4, ?5, 0, 10, 10)",
            params![format!("gone-{show}-{season}-{episode}"), format!("gone-{show}"), show, season, episode]).unwrap();
    }

    /// Plays in the trash move with their title, so an undo puts them back on the item that is really there: a title
    /// whose only play is in the trash is orphaned all the same, and moved like any other.
    #[test]
    fn plays_in_the_trash_move_with_their_title() {
        let conn = migrated();
        conn.execute_batch(
            "INSERT INTO items(id, type, name, production_year, provider_ids, library_id, updated_at) VALUES ('new1', 'Movie', 'Big Buck Bunny', 2008, '{\"Tmdb\":\"10378\"}', 'lib', 1);
             INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, deleted_at) VALUES
                (1, 'live', 'u', 'u', 'old1', 'Big Buck Bunny (2008) [tmdbid-10378]', 'Movie', 0, 10, 10, 50),
                (2, 'live', 'u', 'u', 'old1', 'Big Buck Bunny (2008) [tmdbid-10378]', 'Movie', 100, 110, 10, NULL);",
        )
        .unwrap();
        relink_orphans(&conn, 600).unwrap();
        let moved: Vec<(String, Option<i64>)> = conn.prepare("SELECT item_id, deleted_at FROM playbacks ORDER BY id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(moved, [("new1".into(), Some(50)), ("new1".into(), None)], "the play in the trash stayed on the old id");
        // And a title whose only play is in the trash.
        conn.execute_batch("UPDATE playbacks SET item_id = 'old2' WHERE id = 1").unwrap();
        relink_orphans(&conn, 600).unwrap();
        assert_eq!(conn.query_row("SELECT item_id FROM playbacks WHERE id = 1", [], |r| r.get::<_, String>(0)).unwrap(), "new1");
    }

    /// A track is known by its name, and a name like "Intro" is on half the albums there are: the plays of a deleted album's
    /// "Intro" moved onto the one other "Intro" in the library, another artist's, for good. A track needs its artist and
    /// album to agree where both are known; the same album added again still takes its plays back.
    #[test]
    fn a_track_is_only_ever_the_same_track_on_the_same_album() {
        let c = migrated();
        c.execute_batch(
            "INSERT INTO items(id, type, name, album, album_artist, removed, updated_at) VALUES
                ('gone', 'Audio', 'Intro', 'First Light', 'Alpha', 1, 1),
                ('theirs', 'Audio', 'Intro', 'Second Sun', 'Beta', 0, 1),
                ('gone2', 'Audio', 'Outro', 'First Light', 'Alpha', 1, 1),
                ('again', 'Audio', 'Outro', 'First Light', 'Alpha', 0, 1);
             INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
                (1, 'live', 'u', 'u', 'gone', 'Intro', 'Audio', 0, 60, 60),
                (2, 'live', 'u', 'u', 'gone2', 'Outro', 'Audio', 100, 160, 60);",
        )
        .unwrap();
        relink_orphans(&c, 600).unwrap();
        let at = |id: i64| c.query_row("SELECT item_id FROM playbacks WHERE id = ?1", [id], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!(at(1), "gone", "another artist's track of the same name");
        assert_eq!(at(2), "again", "the same album, added again");
    }

    /// The same title written another way: other punctuation ("-" for "–"), other case, accents, or a year Jellyfin put
    /// into the name itself, as in "JoJo's Bizarre Adventure (2012)".
    #[test]
    fn a_title_is_found_however_its_name_is_punctuated_or_dated() {
        let c = migrated();
        c.execute_batch(
            "INSERT INTO items(id, type, name, production_year, updated_at) VALUES ('sw1', 'Movie', 'Star Wars: Episode I – The Phantom Menace', 1999, 1),
                ('poke', 'Movie', 'Pokémon: The First Movie', 1998, 1), ('jojo', 'Series', 'JoJo''s Bizarre Adventure (2012)', 2012, 1);
             INSERT INTO items(id, type, name, series_id, parent_index_number, index_number, updated_at) VALUES ('jojo11', 'Episode', 'Phantom Blood', 'jojo', 1, 1, 1);",
        )
        .unwrap();
        orphan_film(&c, "Star Wars: Episode I - The Phantom Menace (1999)");
        orphan_film(&c, "POKEMON: THE FIRST MOVIE");
        orphan_episode(&c, "JoJo's Bizarre Adventure", 1, 1);
        relink_orphans(&c, 600).unwrap();
        assert_eq!(now_at(&c, "Star Wars: Episode I – The Phantom Menace"), "sw1", "a hyphen for a dash");
        assert_eq!(now_at(&c, "Pokémon: The First Movie"), "poke", "case and accents");
        assert_eq!(now_at(&c, "JoJo's Bizarre Adventure (2012)"), "jojo11", "a year in the library's name");
    }

    /// Plex, Tautulli or an old library may know a title by its original-language name (오징어 게임 for Squid Game), which
    /// Jellyfin keeps beside its own.
    #[test]
    fn a_title_is_found_by_its_original_name() {
        let c = migrated();
        c.execute_batch(
            "INSERT INTO items(id, type, name, original_title, production_year, updated_at) VALUES
                ('squid', 'Series', 'Squid Game', '오징어 게임', 2021, 1),
                ('quiet', 'Movie', 'All Quiet on the Western Front', 'Im Westen nichts Neues', 2022, 1);
             INSERT INTO items(id, type, name, series_id, parent_index_number, index_number, updated_at) VALUES ('squid21', 'Episode', 'Bread and Lottery', 'squid', 2, 1, 1);",
        )
        .unwrap();
        orphan_episode(&c, "오징어 게임", 2, 1);
        orphan_film(&c, "Im Westen nichts Neues (2022)");
        relink_orphans(&c, 600).unwrap();
        assert_eq!(now_at(&c, "Squid Game"), "squid21");
        assert_eq!(now_at(&c, "All Quiet on the Western Front"), "quiet");
    }

    /// Each orphan is looked up in what one read of the library found, not by asking the library again: a search there for
    /// every orphan, by a provider id or an original title no index has, made thousands of orphans and thousands of titles
    /// their product, held inside an import's write lock and at every start.
    #[test]
    fn many_orphans_among_many_titles_are_relinked_in_one_read_of_the_library() {
        let c = migrated();
        c.execute_batch(
            "WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < 3000)
             INSERT INTO items(id, type, name, original_title, production_year, provider_ids, updated_at)
             SELECT 'film' || i, 'Movie', 'Film ' || i, 'Originalfilm ' || i, 2000, '{\"Tmdb\":\"' || i || '\"}', 1 FROM k;
             WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < 3000)
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
             SELECT 'jellystat', 'u', 'u', 'gone' || i, 'Lost ' || i || ' (2000) [tmdbid-x' || i || ']', 'Movie', i, i + 10, 10 FROM k;",
        )
        .unwrap();
        orphan_film(&c, "Something [tmdbid-17]");
        orphan_film(&c, "ORIGINALFILM 18 (2000)");
        orphan_film(&c, "film 19");
        let r = relink_orphans(&c, 600).unwrap();
        assert_eq!((now_at(&c, "Film 17"), now_at(&c, "Film 18"), now_at(&c, "Film 19")), ("film17".into(), "film18".into(), "film19".into()));
        assert_eq!((r.titles, r.names_cleaned), (3, 3000));
        // Held by the reads of the library, not by the clock: one for 3,003 orphans among 3,000 films, where it was
        // one search for each of them.
        assert_eq!(r.library_reads, 1);
    }

    /// A year is the server's or an import's to say: one no film could have is compared without a wrap or a panic, and
    /// re-linking runs at every start, so a panic there stopped every start.
    #[test]
    fn a_year_no_film_could_have_is_simply_another_year() {
        let c = migrated();
        c.execute("INSERT INTO items(id, type, name, production_year, updated_at) VALUES ('odd', 'Movie', 'Sintel', ?1, 1)", [i64::MIN]).unwrap();
        orphan_film(&c, "Sintel (2010)");
        relink_orphans(&c, 600).unwrap();
        assert_eq!(now_at(&c, "Sintel (2010)"), "gone-Sintel (2010)");
    }

    /// Release years differ by a year between catalogues (Plex has Kingsman in 2014, Jellyfin in 2015); two is a remake.
    #[test]
    fn a_year_one_off_is_the_same_title_and_a_name_two_titles_share_is_neither() {
        let c = migrated();
        c.execute_batch(
            "INSERT INTO items(id, type, name, production_year, updated_at) VALUES ('kings', 'Movie', 'Kingsman: The Secret Service', 2015, 1),
                ('twinsA', 'Movie', 'Twins', 1988, 1), ('twinsB', 'Movie', 'Twins', 2024, 1),
                ('rain1', 'Movie', 'Black Rain', 1989, 1), ('rain2', 'Movie', 'Black Rain', 1990, 1);",
        )
        .unwrap();
        orphan_film(&c, "Kingsman: The Secret Service (2014)");
        orphan_film(&c, "Twins (1990)");
        orphan_film(&c, "Black Rain (1989)");
        relink_orphans(&c, 600).unwrap();
        assert_eq!(now_at(&c, "Kingsman: The Secret Service"), "kings", "one year apart");
        assert_eq!(now_at(&c, "Twins (1990)"), "gone-Twins (1990)", "two years from either: neither");
        assert_eq!(now_at(&c, "Black Rain"), "rain1", "the exact year wins over the one beside it");
    }

    #[test]
    fn finding_what_is_orphaned_walks_the_titles_not_the_plays() {
        // It runs at every start and after every library read, and nearly always finds nothing. Grouping every play by
        // title to ask each group whether its title is still there took 3.3 s on a million plays; stepping from one
        // title to the next through the title index asks one question per title.
        let c = migrated();
        c.execute_batch(
            "INSERT INTO items(id, type, name, removed, updated_at) VALUES ('here', 'Movie', 'Sintel', 0, 0), ('gone', 'Movie', 'Old cut', 1, 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'here', 'Sintel', 'Movie', 1, 2, 1), ('live', 'u1', 'alice', 'gone', 'Old cut', 'Movie', 3, 4, 1),
               ('live', 'u1', 'alice', 'never', 'Lost', 'Movie', 5, 6, 1), ('live', 'u2', 'bob', 'never', 'Lost', 'Movie', 7, 8, 1);",
        )
        .unwrap();
        let found: Vec<String> = c.prepare(ORPHANS_SQL).unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(found, ["gone", "never"]);
        let plan: Vec<String> = c.prepare(&format!("EXPLAIN QUERY PLAN {ORPHANS_SQL}")).unwrap().query_map([], |r| r.get::<_, String>(3)).unwrap().map(Result::unwrap).collect();
        assert!(!plan.iter().any(|p| p.starts_with("SCAN playbacks")), "{plan:?}");
    }

    /// A library missing from one list of libraries (a bad answer, or one an administrator took out and put back) keeps
    /// its plays for a while: moved onto another library's copy of the same film at once, they stayed there when the library
    /// came back with the same ids. Gone for longer than that, they are relinked as any other.
    #[test]
    fn plays_of_a_library_that_just_went_missing_wait_before_they_are_relinked() {
        let mut c = migrated();
        let now = crate::db::now();
        c.execute_batch(&format!(
            "INSERT INTO libraries(id, name, removed, updated_at) VALUES ('films', 'Films', 0, {now}), ('films4k', 'Films 4K', 0, {now});
             INSERT INTO items(id, type, name, production_year, provider_ids, library_id, updated_at) VALUES
                ('hd', 'Movie', 'Big Buck Bunny', 2008, '{{\"Tmdb\":\"10378\"}}', 'films', {now}),
                ('uhd', 'Movie', 'Big Buck Bunny', 2008, '{{\"Tmdb\":\"10378\"}}', 'films4k', {now});
             INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, library_id, started_at, ended_at, duration_s)
                VALUES (1, 'live', 'u', 'u', 'hd', 'Big Buck Bunny (2008) [tmdbid-10378]', 'Movie', 'films', 0, 10, 10);"
        ))
        .unwrap();
        let lists_only_4k = [serde_json::json!({ "id": "films4k", "name": "Films 4K", "collection_type": "movies" })];
        assert_eq!(crate::sync::store_libraries(&mut c, &lists_only_4k, false, now + 1).unwrap(), None);
        relink_orphans(&c, 600).unwrap();
        let on = |c: &Connection| -> String { c.query_row("SELECT item_id FROM playbacks WHERE id = 1", [], |r| r.get(0)).unwrap() };
        assert_eq!(on(&c), "hd", "a library one list left out took its plays to the 4K copy");
        c.execute("UPDATE libraries SET updated_at = ?1 WHERE id = 'films'", [now - 3 * 86_400]).unwrap();
        relink_orphans(&c, 600).unwrap();
        assert_eq!(on(&c), "uhd", "a library gone for days lends its plays to the copy that is there");
    }

    #[test]
    fn only_the_titles_plays_were_moved_to_are_swept() {
        // A duplicate can only appear where re-linking moved a play. Swept over the whole history instead, re-linking
        // read every imported play at every start and after every library read, under the write lock, to find nothing.
        let c = migrated();
        c.execute_batch(
            "INSERT INTO items(id, type, name, production_year, removed, updated_at) VALUES
                ('new1', 'Movie', 'Big Buck Bunny', 2008, 0, 0), ('i9', 'Movie', 'Sintel', 2010, 0, 0);
             INSERT INTO playbacks(id, source, source_id, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
               (1, 'live',         NULL,   'u1', 'alice', 'new1', 'Big Buck Bunny',        'Movie', 1000, 4600, 3600),
               (2, 'jellystat',    'js:1', 'u1', 'alice', 'old1', 'Big Buck Bunny (2008)', 'Movie', 1000, 4600, 3600),
               -- a pair on a title nothing was moved to: not this pass's business
               (3, 'jellystat',    'js:2', 'u1', 'alice', 'i9',   'Sintel',                'Movie', 9000, 9900, 900),
               (4, 'streamystats', 'ss:2', 'u1', 'alice', 'i9',   'Sintel',                'Movie', 9000, 9900, 900);",
        )
        .unwrap();
        let r = relink_orphans(&c, 600).unwrap();
        assert_eq!((r.titles, r.duplicates_removed), (1, 1));
        // …and says where plays landed, so whoever asked can regroup those titles: moved plays keep their old times.
        assert_eq!(r.moved_to, ["new1"]);
        let left: Vec<i64> = c.prepare("SELECT id FROM playbacks ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(left, [1, 3, 4]);
    }

    /// History imported before a second title under one Plex key had an id of its own: both are under `plex:12`, and each
    /// is moved by its own name and numbers, never by the greatest of everything under the key.
    #[test]
    fn two_titles_stored_under_one_plex_key_are_moved_each_to_its_own() {
        let c = migrated();
        c.execute_batch(
            "INSERT INTO items(id, type, name, production_year, updated_at) VALUES ('bunny', 'Movie', 'Big Buck Bunny', 2008, 1), ('sintel', 'Movie', 'Sintel', 2010, 1),
                ('orbit', 'Series', 'Low Orbit', 2021, 1);
             INSERT INTO items(id, type, name, series_id, parent_index_number, index_number, updated_at) VALUES ('orbit15', 'Episode', 'Fifth', 'orbit', 1, 5, 1), ('orbit35', 'Episode', 'Moon', 'orbit', 3, 5, 1);
             INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, series_id, series_name, season_number, episode_number, started_at, ended_at, duration_s) VALUES
                (1, 'tautulli', 'u', 'u', 'plex:12', 'Big Buck Bunny (2008)', 'Movie', NULL, NULL, NULL, NULL, 0, 10, 10),
                (2, 'tautulli', 'u', 'u', 'plex:12', 'Sintel (2010)', 'Movie', NULL, NULL, NULL, NULL, 100, 110, 10),
                (3, 'tautulli', 'u', 'u', 'plex:20', 'Fifth', 'Episode', 'plex:9', 'Low Orbit', 1, 5, 200, 210, 10),
                (4, 'tautulli', 'u', 'u', 'plex:20', 'Old one', 'Episode', 'plex:30', 'Kelp Farm', 3, 2, 300, 310, 10),
                (5, 'tautulli', 'u', 'u', 'plex:12', 'Old one', 'Episode', 'plex:30', 'Kelp Farm', 3, 2, 400, 410, 10);",
        )
        .unwrap();
        relink_orphans(&c, 600).unwrap();
        let rows: Vec<(String, String, Option<i64>, Option<i64>)> = c.prepare("SELECT item_id, item_name, season_number, episode_number FROM playbacks ORDER BY id").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(rows, [
            ("bunny".into(), "Big Buck Bunny".into(), None, None),
            ("sintel".into(), "Sintel".into(), None, None),
            ("orbit15".into(), "Fifth".into(), Some(1), Some(5)),
            ("plex:20".into(), "Old one".into(), Some(3), Some(2)),
            ("plex:12".into(), "Old one".into(), Some(3), Some(2)),
        ], "what is not on the server stays as it was stored");
    }

    /// A renumbered episode keeps its id, so its plays may say two numbers. It is looked for by the numbers one play has,
    /// the latest, and never by the greater season of one and the greater episode of another.
    #[test]
    fn an_episode_is_looked_for_by_numbers_one_play_really_has() {
        let c = migrated();
        c.execute_batch(
            "INSERT INTO items(id, type, name, updated_at) VALUES ('orbit', 'Series', 'Low Orbit', 1);
             INSERT INTO items(id, type, name, series_id, parent_index_number, index_number, updated_at) VALUES ('orbit23', 'Episode', 'Third', 'orbit', 2, 3, 1), ('orbit210', 'Episode', 'Tenth', 'orbit', 2, 10, 1);
             INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, series_id, series_name, season_number, episode_number, started_at, ended_at, duration_s) VALUES
                (1, 'live', 'u', 'u', 'gone', 'Third', 'Episode', 'orbit', 'Low Orbit', 1, 10, 0, 10, 10),
                (2, 'live', 'u', 'u', 'gone', 'Third', 'Episode', 'orbit', 'Low Orbit', 2, 3, 100, 110, 10);",
        )
        .unwrap();
        relink_orphans(&c, 600).unwrap();
        let at: Vec<String> = c.prepare("SELECT item_id FROM playbacks ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(at, ["orbit23", "orbit23"]);
    }
}
