//! Group watching: different people playing the same title at the same time.
//!
//! Jellyfin does not expose SyncPlay groups through its sessions, so a group is inferred:
//! plays of one item by at least two different users that start within `group_window_s` of
//! each other, or end within it at nearly the same measured place, and overlap long enough to
//! have been watched together. Real history shows why the window cannot be a few seconds: polling
//! jitter and "you press play, I'm a moment late" spread genuine group starts over up to a minute.
//! The end rule is SyncPlay with a late joiner, whose start can be minutes after the first.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::Result;
use axum::Json;
use axum::extract::{Query, State};
use serde_json::{Value, json};

use crate::auth::AuthUser;
use crate::db::SqlValue;
use crate::db::rusqlite::{Connection, params, params_from_iter};
use crate::state::{ApiResult, App};
use crate::stats::{FilterQuery, Scope};

/// Two plays were "together" only if they shared at least this much time.
pub(crate) const MIN_OVERLAP_S: i64 = 120;

struct Row {
    id: i64,
    user: String,
    start: i64,
    end: i64,
    /// Where the play stopped, when that was measured (FinStats' own plays, Streamystats' with a runtime).
    stop: Option<i64>,
}

/// How many plays starting (or ending) after one a play is compared with. An evening together is a handful of people;
/// without a bound, plays starting in one crowded minute were each compared with every other.
const PEERS: usize = 256;

#[cfg(test)]
thread_local! {
    /// How many pairs the grouping has looked at on this thread. Its tests hold it to a count of work, never to a
    /// clock: a clock says how fast the machine is, and a slow one failed them.
    static COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Notes `n` pairs looked at, for the tests; outside them it is nothing.
#[cfg(test)]
fn compared(n: usize) {
    COMPARED.with(|c| c.set(c.get() + n));
}
#[cfg(not(test))]
fn compared(_: usize) {}

/// A play shorter than `MIN_OVERLAP_S` cannot have overlapped anybody's for that long, so it is in no group.
fn long_enough(r: &Row) -> bool {
    r.end - r.start >= MIN_OVERLAP_S
}

/// Given one item's plays in start order, the plays that belong to a group: (play id, group id). Two ways to be
/// together, and a group is everything either joins: starts within the window of one another, or ends within it at
/// nearly the same measured place (`max(window, 30)` s, as for live streams). The second is SyncPlay with a late
/// joiner: the first waits paused at the start for minutes, so the starts prove nothing, and from then on every pause
/// lands on both.
///
/// Somebody with more than one play overlapping a group is left out of it, and the rest are grouped again without
/// them: keeping a title playing in rotation, a new play every minute, started with everyone who played it meanwhile,
/// and told whoever did so who they were and how long they watched. One person watching with others plays it once.
fn cluster(rows: &[Row], window_s: i64) -> Vec<(i64, i64)> {
    let mut left_out = vec![false; rows.len()];
    loop {
        let (mut of, grouped) = link(rows, window_s, &left_out);
        let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
        for k in (0..rows.len()).filter(|&k| grouped[k]) {
            members.entry(root(&mut of, k)).or_default().push(k);
        }
        let looking = if members.is_empty() { vec![] } else { looking(rows, members.values()) };
        if looking.is_empty() {
            let mut lowest: HashMap<usize, i64> = HashMap::new();
            for (&r, ks) in &members {
                lowest.insert(r, ks.iter().map(|&k| rows[k].id).min().unwrap_or(0));
            }
            return (0..rows.len()).filter(|&k| grouped[k]).map(|k| (rows[k].id, lowest[&root(&mut of, k)])).collect();
        }
        let looking = Lookers::new(&looking);
        for (k, row) in rows.iter().enumerate() {
            if looking.has(row) {
                left_out[k] = true;
            }
        }
    }
}

fn root(of: &mut [usize], i: usize) -> usize {
    let mut r = i;
    while of[r] != r {
        r = of[r];
    }
    of[i] = r;
    r
}

/// Who, in any of these groups, has more than one play overlapping the group's span (its first start to its last end),
/// with that span. Each person's plays are looked up by start, and at most `PEERS` of those that began before the end
/// of the span are looked at.
fn looking<'a, 'g>(rows: &'a [Row], groups: impl Iterator<Item = &'g Vec<usize>>) -> Vec<(&'a str, i64, i64)> {
    let mut of_user: HashMap<&str, Vec<usize>> = HashMap::new();
    for (k, row) in rows.iter().enumerate() {
        of_user.entry(row.user.as_str()).or_default().push(k);
    }
    let mut out = vec![];
    let mut pairs = 0usize;
    for ks in groups {
        let (from, to) = (ks.iter().map(|&k| rows[k].start).min().unwrap_or(0), ks.iter().map(|&k| rows[k].end).max().unwrap_or(0));
        let people: BTreeSet<&str> = ks.iter().map(|&k| rows[k].user.as_str()).collect();
        for who in people {
            let mine = &of_user[who];
            let before_end = mine.partition_point(|&k| rows[k].start < to);
            let overlapping = mine[..before_end].iter().rev().take(PEERS).inspect(|_| pairs += 1).filter(|&&k| rows[k].end > from).take(2).count();
            if overlapping > 1 {
                out.push((who, from, to));
            }
        }
    }
    compared(pairs);
    out
}

/// The spans [`looking`] found, by person: each person's in the order they begin, each with the latest end of those up
/// to it. Whether a play overlaps one of its person's spans is then one binary search. Comparing every play with every
/// span was not bounded by `PEERS`: two people keeping a title in rotation made a span for every play.
struct Lookers<'a>(HashMap<&'a str, Vec<(i64, i64)>>);

impl<'a> Lookers<'a> {
    fn new(spans: &[(&'a str, i64, i64)]) -> Self {
        let mut of: HashMap<&str, Vec<(i64, i64)>> = HashMap::new();
        for &(who, from, to) in spans {
            of.entry(who).or_default().push((from, to));
        }
        for spans in of.values_mut() {
            spans.sort_unstable();
            let mut latest = i64::MIN;
            for (_, to) in spans.iter_mut() {
                latest = latest.max(*to);
                *to = latest;
            }
        }
        Lookers(of)
    }

    /// Whether the play overlaps one of its person's spans: of those that begin before it ends, one ends after it began.
    fn has(&self, row: &Row) -> bool {
        self.0.get(row.user.as_str()).is_some_and(|spans| {
            let before_end = spans.partition_point(|&(from, _)| {
                compared(1);
                from < row.end
            });
            before_end > 0 && spans[before_end - 1].1 > row.start
        })
    }
}

/// The joining itself, over the plays not left out: the union-find of every pair that is together, and which plays are.
fn link(rows: &[Row], window_s: i64, left_out: &[bool]) -> (Vec<usize>, Vec<bool>) {
    let overlap = |a: &Row, b: &Row| a.end.min(b.end) - a.start.max(b.start) >= MIN_OVERLAP_S;
    let mut of: Vec<usize> = (0..rows.len()).collect();
    let mut grouped = vec![false; rows.len()];
    let join = |of: &mut Vec<usize>, a: usize, b: usize| {
        let (ra, rb) = (root(of, a), root(of, b));
        of[ra.max(rb)] = ra.min(rb);
    };
    let counts = |k: usize| !left_out[k] && long_enough(&rows[k]);
    let mut pairs = 0usize;
    // Starts: a play joins another person's that began within the window of its own start, never one that began
    // within the window of a third play's. Chaining start to start let anyone keep a title playing back to back all
    // evening and so put everyone who played it that evening into one group with each other.
    for a in (0..rows.len()).filter(|&a| counts(a)) {
        for b in (a + 1..rows.len()).take_while(|&b| rows[b].start - rows[a].start <= window_s).take(PEERS) {
            pairs += 1;
            if !left_out[b] && rows[b].user != rows[a].user && overlap(&rows[a], &rows[b]) {
                grouped[a] = true;
                grouped[b] = true;
                join(&mut of, a, b);
            }
        }
    }
    // Ends: only plays whose stop was measured, compared with those ending within the window after them.
    let near = window_s.max(30);
    let mut by_end: Vec<usize> = (0..rows.len()).filter(|&k| rows[k].stop.is_some() && counts(k)).collect();
    by_end.sort_by_key(|&k| rows[k].end);
    for (x, &a) in by_end.iter().enumerate() {
        for &b in by_end[x + 1..].iter().take_while(|&&b| rows[b].end - rows[a].end <= window_s).take(PEERS) {
            pairs += 1;
            let (ra, rb) = (&rows[a], &rows[b]);
            if ra.user != rb.user && (ra.stop.unwrap_or(0) - rb.stop.unwrap_or(0)).abs() <= near && overlap(ra, rb) {
                grouped[a] = true;
                grouped[b] = true;
                join(&mut of, a, b);
            }
        }
    }
    compared(pairs);
    (of, grouped)
}

/// How many companions a live stream names; its group's size says how many there are in all.
pub const COMPANIONS_NAMED: usize = 6;

/// The same idea for streams that are running right now: same title, different people, and either
/// started within the window or sitting at nearly the same position. While something is playing,
/// position is the stronger signal; start times are only as exact as the moment FinStats first
/// noticed each stream. Adds `"group": {"size", "with": [{user_id, user_name}]}` to each member.
#[cfg(test)]
pub fn mark_live(sessions: &mut [Value], window_s: i64) {
    mark_live_with(sessions, window_s, &HashSet::new());
}

/// Which (person, title) of these streams follows a play of the same title by the same person that ended within the
/// window before it began: somebody playing a title from one device after another, who is looking, not watching. Read
/// only when a title has more than one person on it, through the index on when plays ended.
pub fn replayed(conn: &Connection, sessions: &[Value], window_s: i64) -> Result<HashSet<(String, String)>> {
    let mut people_on: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for s in sessions {
        if let (Some(item), Some(user)) = (s["item_id"].as_str(), s["user_id"].as_str()) {
            people_on.entry(item).or_default().insert(user);
        }
    }
    // A title is in the map only where a stream of it named its person, so it is looked up, never indexed.
    let shared: Vec<&Value> = sessions.iter().filter(|s| s["item_id"].as_str().is_some_and(|i| people_on.get(i).is_some_and(|people| people.len() > 1))).collect();
    let Some(earliest) = shared.iter().filter_map(|s| s["started_at"].as_i64()).min() else { return Ok(HashSet::new()) };
    let ended: HashMap<(String, String), i64> = conn
        .prepare("SELECT user_id, item_id, MAX(ended_at) FROM visible_playbacks WHERE active = 0 AND ended_at >= ?1 GROUP BY user_id, item_id")?
        .query_map([earliest.saturating_sub(window_s)], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    Ok(shared
        .iter()
        .filter_map(|s| {
            let key = (s["user_id"].as_str()?.to_string(), s["item_id"].as_str()?.to_string());
            let started = s["started_at"].as_i64()?;
            ended.get(&key).is_some_and(|&at| at >= started.saturating_sub(window_s)).then_some(key)
        })
        .collect())
}

/// [`mark_live`], with the streams [`replayed`] found: they name nobody to whoever may see only themselves, and are
/// named to nobody there.
pub fn mark_live_with(sessions: &mut [Value], window_s: i64, replayed: &HashSet<(String, String)>) {
    let near = window_s.max(30);
    let looking: Vec<bool> = sessions
        .iter()
        .map(|s| !replayed.is_empty() && matches!((s["user_id"].as_str(), s["item_id"].as_str()), (Some(u), Some(i)) if replayed.contains(&(u.to_string(), i.to_string()))))
        .collect();
    // Read what the comparison needs once, as plain values: looking fields up in JSON for every pair of streams is
    // what made 10,000 streams take 40 s. People become small numbers, so "already counted" is one array lookup.
    let mut people: HashMap<String, usize> = HashMap::new();
    let facts: Vec<Fact> = sessions
        .iter()
        .map(|s| {
            let n = people.len();
            let who = *people.entry(s["user_id"].to_string()).or_insert(n);
            (who, s["position_s"].as_i64(), s["started_at"].as_i64())
        })
        .collect();
    let mut titles: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, s) in sessions.iter().enumerate() {
        titles.entry(s["item_id"].to_string()).or_default().push(i);
    }
    // For whoever may see only themselves (`alone`): a position anybody may seek to proves nothing about who is there,
    // and somebody with the title playing more than once is looking, not watching.
    let (everyone, alone) = live_groups(&facts, &looking, people.len(), &titles, window_s, near);
    let named = |sessions: &[Value], group: Option<(usize, Vec<usize>)>| {
        group.map(|(size, named)| {
            let with: Vec<Value> = named.into_iter().map(|o| json!({ "user_id": sessions[o]["user_id"], "user_name": sessions[o]["user_name"] })).collect();
            json!({ "size": size + 1, "with": with })
        })
    };
    for (i, (all, own)) in everyone.into_iter().zip(alone).enumerate() {
        if let Some(g) = named(sessions, all) {
            sessions[i]["group"] = g;
        }
        if let Some(g) = named(sessions, own) {
            sessions[i]["group_seen_alone"] = g;
        }
    }
}

/// A live stream as grouping reads it: its person (as a small number), position and start.
type Fact = (usize, Option<i64>, Option<i64>);

/// Each stream's companions: how many, and the first `COMPANIONS_NAMED`.
type Live = Vec<Option<(usize, Vec<usize>)>>;

/// Each stream's companions on the same title (how many, and the first `COMPANIONS_NAMED`), read two ways in one pass:
/// people whose stream started within the window of its own or sits within `near` of its position, and, for whoever may
/// see only themselves, people who started with it, unless its own person has the title playing more than once.
fn live_groups(facts: &[Fact], looking: &[bool], people: usize, titles: &HashMap<String, Vec<usize>>, window_s: i64, near: i64) -> (Live, Live) {
    let close = |a: Option<i64>, b: Option<i64>, within: i64| matches!((a, b), (Some(p), Some(q)) if (p - q).abs() <= within);
    let (mut counted, mut counted_alone) = (vec![usize::MAX; people], vec![usize::MAX; people]);
    let mut streams_of = vec![0usize; people];
    let (mut all, mut alone): (Live, Live) = (vec![None; facts.len()], vec![None; facts.len()]);
    let mut pairs = 0usize;
    for streams in titles.values() {
        for &a in streams {
            streams_of[facts[a].0] = 0;
        }
        for &a in streams {
            streams_of[facts[a].0] += 1;
        }
        for &a in streams {
            let (me, pos, started) = facts[a];
            let single = streams_of[me] == 1 && !looking[a];
            counted[me] = a;
            counted_alone[me] = a;
            let (mut size, mut named, mut size_alone, mut named_alone) = (0usize, Vec::new(), 0usize, Vec::new());
            for &b in streams {
                pairs += 1;
                let (who, p, s) = facts[b];
                let started_with = close(started, s, window_s);
                if counted[who] != a && (started_with || close(pos, p, near)) {
                    counted[who] = a;
                    size += 1;
                    if named.len() < COMPANIONS_NAMED {
                        named.push(b);
                    }
                }
                if single && !looking[b] && counted_alone[who] != a && started_with {
                    counted_alone[who] = a;
                    size_alone += 1;
                    if named_alone.len() < COMPANIONS_NAMED {
                        named_alone.push(b);
                    }
                }
            }
            if size > 0 {
                all[a] = Some((size, named));
            }
            if size_alone > 0 {
                alone[a] = Some((size_alone, named_alone));
            }
        }
    }
    compared(pairs);
    (all, alone)
}

/// The plays whose group changes (play, its new group), and how many groups there are.
type Plan = (Vec<(i64, Option<i64>)>, usize);

/// What the clustering says should change: (play, its new group), and how many groups there are. It only reads, and
/// holds no transaction: one SELECT is its own snapshot, and a title's whole history may take a while to cluster, which
/// inside a write transaction kept every other write waiting (the collector's included).
fn plan(conn: &Connection, window_s: i64, only_item: Option<&str>) -> Result<Plan> {
    let filter = if only_item.is_some() { "AND item_id = ?1" } else { "" };
    let args: Vec<SqlValue> = only_item.map(|i| vec![i.to_string().into()]).unwrap_or_default();
    let mut stmt = conn.prepare(&format!("SELECT item_id, id, user_id, started_at, ended_at, group_id, position_s FROM visible_playbacks WHERE 1 = 1 {filter} ORDER BY item_id, started_at, id"))?;
    let mut rows = stmt.query(params_from_iter(args.iter()))?;
    // Each title's plays with the group they have now; what the clustering says is compared with it, and only the
    // plays whose group actually changes are written. (Resetting every group to NULL and writing them all back
    // rewrote every grouped play of the history each time: at start-up, after every import, after every play.)
    let mut changes: Vec<(i64, Option<i64>)> = vec![];
    let mut found: BTreeSet<i64> = BTreeSet::new();
    let mut current: Option<String> = None;
    let mut batch: Vec<Row> = vec![];
    let mut had: Vec<Option<i64>> = vec![];
    let mut flush = |batch: &mut Vec<Row>, had: &mut Vec<Option<i64>>| {
        let assigned: HashMap<i64, i64> = if batch.len() >= 2 { cluster(batch, window_s).into_iter().collect() } else { HashMap::new() };
        for (row, now) in batch.iter().zip(had.iter()) {
            let want = assigned.get(&row.id).copied();
            if want != *now {
                changes.push((row.id, want));
            }
        }
        found.extend(assigned.values());
        batch.clear();
        had.clear();
    };
    while let Some(r) = rows.next()? {
        let item: String = r.get(0)?;
        if current.as_deref() != Some(item.as_str()) {
            flush(&mut batch, &mut had);
            current = Some(item);
        }
        batch.push(Row { id: r.get(1)?, user: r.get(2)?, start: r.get(3)?, end: r.get(4)?, stop: r.get(6)? });
        had.push(r.get(5)?);
    }
    flush(&mut batch, &mut had);
    Ok((changes, found.len()))
}

/// (Re)assign `group_id` for one item, or for everything. Returns the number of groups found. The groups are worked
/// out first, without the write lock, and only what changed is written under it.
pub fn detect(conn: &mut Connection, window_s: i64, only_item: Option<&str>) -> Result<usize> {
    let (changes, groups) = plan(conn, window_s, only_item)?;
    if changes.is_empty() {
        return Ok(groups);
    }
    let tx = conn.transaction()?;
    {
        let mut set = tx.prepare("UPDATE playbacks SET group_id = ?2 WHERE id = ?1")?;
        for (id, group_id) in &changes {
            set.execute(params![id, group_id])?;
        }
    }
    tx.commit()?;
    Ok(groups)
}

/// What a start regrouped: the whole history, or the titles played since the one before.
#[derive(Debug, PartialEq)]
pub enum Regrouped {
    Everything,
    Titles(usize),
}

/// Which FinStats, with which window, last regrouped at a start, and when that began. Not in a backup (only the `settings`
/// key is), so a restore never brings another install's record along.
const REGROUPED_KEY: &str = "groups_detected";

/// Which rule `cluster` groups by. A new rule regroups the whole history once, even under the same version and window:
/// 2 is "or ended together at the same place" (2.3.0), which found SyncPlay evenings with a late joiner; 3 joins a play
/// only to one that started within the window of its own start (2.3.1), so plays back to back no longer chain strangers;
/// 4 leaves out of a group whoever has more than one play overlapping it, so plays in rotation group nobody.
const RULE: i64 = 4;

/// The start-up pass. A play that ends regroups its title at once, and an import, a restore or a new window regroup
/// everything themselves, so a start has only to catch what the last run left behind: plays it was still recording
/// when it stopped, and every one of those was saved after that run's start, with `ended_at` at or past `now` as it was
/// then. Regrouping the whole history at every start instead took 24 s on ten million plays. A different version of
/// FinStats, or a different window, still regroups everything: the rule itself may be what changed. `now` is when
/// this pass begins.
pub fn regroup_at_start(conn: &mut Connection, window_s: i64, now: i64) -> Result<Regrouped> {
    let version = env!("CARGO_PKG_VERSION");
    let last: Option<Value> = crate::db::get_setting(conn, REGROUPED_KEY)?.and_then(|s| serde_json::from_str(&s).ok());
    let since = last.filter(|l| l["version"] == version && l["window_s"] == window_s && l["rule"] == RULE).and_then(|l| l["at"].as_i64());
    let done = match since {
        None => {
            detect(conn, window_s, None)?;
            Regrouped::Everything
        }
        Some(since) => {
            let titles: Vec<String> = conn
                .prepare("SELECT DISTINCT item_id FROM visible_playbacks WHERE ended_at >= ?1 AND item_id IS NOT NULL")?
                .query_map([since], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for title in &titles {
                detect(conn, window_s, Some(title))?;
            }
            Regrouped::Titles(titles.len())
        }
    };
    crate::db::set_setting(conn, REGROUPED_KEY, &json!({ "version": version, "window_s": window_s, "rule": RULE, "at": now }).to_string())?;
    Ok(done)
}

// ---------------------------------------------------------------- the fold (2.0)
//
// One grouped play as the SELECT hands it over; sessions are folded from these in Rust, and everything
// the page and the recap ask (pairs, time per day, each person's share) is read off the sessions
// by pure functions, so the recap can ask the same questions of one person and one year.

/// One row of the grouped-plays SELECT.
pub struct PlayRow {
    pub group_id: i64,
    pub user_id: String,
    pub user_name: String,
    pub has_image: bool,
    pub duration_s: i64,
    pub started_at: i64,
    pub ended_at: i64,
    pub item: Value,
    pub title_id: String,
    pub title_name: String,
}

/// One person's stay in a session.
#[derive(Clone, Debug)]
pub struct Member {
    pub name: String,
    pub has_image: bool,
    pub duration_s: i64,
}

/// One evening: a group, folded. `started_at` is when its first member pressed play.
pub struct Session {
    pub group_id: i64,
    pub started_at: i64,
    pub item: Value,
    pub title_id: String,
    pub title_name: String,
    pub per_user: BTreeMap<String, Member>,
}

impl Session {
    /// How long at least two people were watching: the second-longest stay.
    pub fn together_s(&self) -> i64 {
        let mut d: Vec<i64> = self.per_user.values().map(|m| m.duration_s).collect();
        d.sort_unstable_by(|a, b| b.cmp(a));
        d.get(1).copied().unwrap_or(0)
    }

    /// Time together as the people in `scoped` had it: for each, the shorter of their stay and the longest
    /// other one (the recap's rule), the longest of those; everybody (`[]`) is `together_s`.
    pub fn together_for(&self, scoped: &[String]) -> i64 {
        if scoped.is_empty() {
            return self.together_s();
        }
        self.per_user
            .iter()
            .filter(|(id, _)| scoped.contains(id))
            .map(|(id, me)| {
                let longest_other = self.per_user.iter().filter(|(o, _)| *o != id).map(|(_, m)| m.duration_s).max().unwrap_or(0);
                me.duration_s.min(longest_other)
            })
            .max()
            .unwrap_or(0)
    }

    /// Everything its members watched, added up.
    pub fn person_s(&self) -> i64 {
        self.per_user.values().map(|m| m.duration_s).sum()
    }

    fn member_json(id: &str, m: &Member) -> Value {
        json!({ "user_id": id, "user_name": m.name, "has_image": m.has_image })
    }
}

/// A span of time, unix seconds: `[since, until)`. `until` is what a window of the past needs: the
/// window before this one, or the recap's one year.
pub struct Window {
    pub since: Option<i64>,
    pub until: Option<i64>,
}

/// Someone in a pair.
#[derive(Clone, Debug)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub has_image: bool,
}

/// Two people and what they have watched together. Time together is the shorter of the two stays,
/// which is theirs alone: a session's own number describes any two of its members.
pub struct Pair {
    pub a: Person,
    pub b: Person,
    pub sessions: i64,
    pub together_s: i64,
    pub last_at: i64,
    pub top_title: Option<(String, String, i64)>,
}

/// The grouped plays in a window, folded into sessions. `user_ids` empty means everyone; otherwise
/// the whole of every group those people were in, which is what lets someone who may only see
/// themselves still see who they were watching with.
pub fn sessions_for(conn: &Connection, w: &Window, library_id: Option<&str>, user_ids: &[String]) -> Result<Vec<Session>> {
    Ok(fold_sessions(grouped_plays(conn, w, library_id, user_ids)?))
}

/// [`sessions_for`] as somebody who may see only themselves (`viewers`) is told it: [`met_by`] them.
pub fn sessions_met_by(conn: &Connection, w: &Window, library_id: Option<&str>, viewers: &[String]) -> Result<Vec<Session>> {
    Ok(fold_sessions(met_by(grouped_plays(conn, w, library_id, viewers)?, viewers)))
}

/// Of each group, the viewers' own plays and the others' plays that ran alongside one of theirs for at least
/// `MIN_OVERLAP_S`, each counted for that time only; a group none of whose others met them is left out. A group is
/// joined through anybody in it, so its whole membership told one person of people their play never met, and each
/// member's whole watch time told them more than the evening did.
pub fn met_by(rows: Vec<PlayRow>, viewers: &[String]) -> Vec<PlayRow> {
    let mut mine: HashMap<i64, Vec<(i64, i64)>> = HashMap::new();
    for r in rows.iter().filter(|r| viewers.contains(&r.user_id)) {
        mine.entry(r.group_id).or_default().push((r.started_at, r.ended_at));
    }
    let kept: Vec<PlayRow> = rows
        .into_iter()
        .filter_map(|mut r| {
            if viewers.contains(&r.user_id) {
                return Some(r);
            }
            let met = mine.get(&r.group_id)?.iter().map(|&(s, e)| e.min(r.ended_at).saturating_sub(s.max(r.started_at))).max()?;
            (met >= MIN_OVERLAP_S).then(|| {
                r.duration_s = r.duration_s.min(met);
                r
            })
        })
        .collect();
    let met: HashSet<i64> = kept.iter().filter(|r| !viewers.contains(&r.user_id)).map(|r| r.group_id).collect();
    kept.into_iter().filter(|r| met.contains(&r.group_id)).collect()
}

/// The grouped plays [`sessions_for`] folds, in group order.
fn grouped_plays(conn: &Connection, w: &Window, library_id: Option<&str>, user_ids: &[String]) -> Result<Vec<PlayRow>> {
    let mut wh = vec!["p.group_id IS NOT NULL".to_string()];
    let mut args: Vec<SqlValue> = vec![];
    // A session belongs whole to the window it started in: every member of a group whose first play started
    // inside it, and none of one that started before it, however the members' own starts fall.
    if w.since.is_some() || w.until.is_some() {
        let mut inner = vec!["g.group_id IS NOT NULL"];
        if let Some(s) = w.since {
            inner.push("g.started_at >= ?");
            args.push(s.into());
        }
        if let Some(u) = w.until {
            inner.push("g.started_at < ?");
            args.push(u.into());
        }
        if let Some(s) = w.since {
            inner.push("NOT EXISTS (SELECT 1 FROM visible_playbacks e WHERE e.group_id = g.group_id AND e.started_at < ?)");
            args.push(s.into());
        }
        wh.push(format!("p.group_id IN (SELECT g.group_id FROM visible_playbacks g WHERE {})", inner.join(" AND ")));
    }
    if let Some(l) = library_id {
        wh.push("p.library_id = ?".into());
        args.push(l.to_string().into());
    }
    if !user_ids.is_empty() {
        let holes = std::iter::repeat_n("?", user_ids.len()).collect::<Vec<_>>().join(", ");
        wh.push(format!("p.group_id IN (SELECT group_id FROM visible_playbacks WHERE user_id IN ({holes}) AND group_id IS NOT NULL)"));
        for u in user_ids {
            args.push(u.clone().into());
        }
    }
    let sql = format!(
        "SELECT p.group_id, p.user_id, COALESCE(u.name, p.user_name), (u.image_tag IS NOT NULL), p.duration_s, p.started_at,
                p.item_id, p.item_name, p.item_type, p.series_id, p.series_name, p.season_number, p.episode_number, p.ended_at
         FROM visible_playbacks p LEFT JOIN users u ON u.id = p.user_id WHERE {} ORDER BY p.group_id, p.started_at",
        wh.join(" AND ")
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(args.iter()), |r| {
        let (item_id, item_name, item_type): (String, String, String) = (r.get(6)?, r.get(7)?, r.get(8)?);
        let (series_id, series_name): (Option<String>, Option<String>) = (r.get(9)?, r.get(10)?);
        Ok(PlayRow {
            group_id: r.get(0)?,
            user_id: r.get(1)?,
            user_name: r.get(2)?,
            has_image: r.get(3)?,
            duration_s: r.get(4)?,
            started_at: r.get(5)?,
            ended_at: r.get(13)?,
            title_id: series_id.clone().unwrap_or_else(|| item_id.clone()),
            title_name: series_name.clone().unwrap_or_else(|| item_name.clone()),
            item: json!({
                "item_id": item_id, "item_name": item_name, "item_type": item_type, "series_id": series_id, "series_name": series_name,
                "season_number": r.get::<_, Option<i64>>(11).unwrap_or(None), "episode_number": r.get::<_, Option<i64>>(12).unwrap_or(None),
                "image_item_id": series_id.clone().unwrap_or_else(|| item_id.clone()),
            }),
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Rows into sessions, one per group, in group order.
pub fn fold_sessions(rows: impl IntoIterator<Item = PlayRow>) -> Vec<Session> {
    let mut sessions: BTreeMap<i64, Session> = BTreeMap::new();
    for r in rows {
        let s = sessions.entry(r.group_id).or_insert_with(|| Session {
            group_id: r.group_id, started_at: r.started_at, item: r.item.clone(), title_id: r.title_id.clone(), title_name: r.title_name.clone(), per_user: BTreeMap::new(),
        });
        s.started_at = s.started_at.min(r.started_at);
        let m = s.per_user.entry(r.user_id).or_insert(Member { name: r.user_name, has_image: r.has_image, duration_s: 0 });
        m.duration_s += r.duration_s;
    }
    sessions.into_values().collect()
}

/// Every pair of people who watched something together, most time together first. With
/// `must_include`, only pairs that include one of those people: a caller who may see only
/// themselves is answered their own pairs and nobody else's.
pub fn pairs(sessions: &[Session], must_include: &[String]) -> Vec<Pair> {
    // A pair so far, and how often it has watched each title: (name, sessions).
    type PerTitle = HashMap<String, (String, i64)>;
    let mut acc: BTreeMap<(String, String), (Pair, PerTitle)> = BTreeMap::new();
    for s in sessions {
        let members: Vec<(&String, &Member)> = s.per_user.iter().collect();
        for (i, (ia, ma)) in members.iter().enumerate() {
            for (ib, mb) in members.iter().skip(i + 1) {
                if !must_include.is_empty() && !must_include.contains(ia) && !must_include.contains(ib) {
                    continue;
                }
                let key = ((*ia).clone(), (*ib).clone());
                let (p, per_title) = acc.entry(key).or_insert_with(|| {
                    (Pair { a: Person { id: (*ia).clone(), name: ma.name.clone(), has_image: ma.has_image },
                            b: Person { id: (*ib).clone(), name: mb.name.clone(), has_image: mb.has_image },
                            sessions: 0, together_s: 0, last_at: 0, top_title: None }, HashMap::new())
                });
                p.sessions += 1;
                p.together_s += ma.duration_s.min(mb.duration_s);
                p.last_at = p.last_at.max(s.started_at);
                let t = per_title.entry(s.title_id.clone()).or_insert((s.title_name.clone(), 0));
                t.1 += 1;
            }
        }
    }
    let mut out: Vec<Pair> = acc
        .into_values()
        .map(|(mut p, per_title)| {
            p.top_title = per_title.into_iter().map(|(id, (name, n))| (id, name, n)).max_by_key(|(id, _, n)| (*n, std::cmp::Reverse(id.clone())));
            p
        })
        .collect();
    out.sort_by_key(|p| (std::cmp::Reverse(p.together_s), std::cmp::Reverse(p.sessions)));
    out
}

/// Per bucket of the caller's choosing (a day, a week): the time together of the sessions that
/// started in it, and everything the scoped people (everyone, when `scoped` is empty) watched in
/// them, which is what "alone" is taken from. A session belongs whole to the bucket it started in.
pub fn per_bucket(sessions: &[Session], scoped: &[String], mut bucket_of: impl FnMut(i64) -> Result<String>) -> Result<BTreeMap<String, (i64, i64)>> {
    let mut out: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for s in sessions {
        let grouped: i64 = s.per_user.iter().filter(|(id, _)| scoped.is_empty() || scoped.contains(id)).map(|(_, m)| m.duration_s).sum();
        let e = out.entry(bucket_of(s.started_at)?).or_insert((0, 0));
        e.0 += s.together_for(scoped);
        e.1 += grouped;
    }
    Ok(out)
}

/// Each person's time in company against their time alone. `totals` is everything each of them
/// watched (user id → name, has_image, seconds); someone in a group but not in the totals has no
/// time alone to speak of. Most together first.
pub fn people_shares(sessions: &[Session], totals: &BTreeMap<String, (String, bool, i64)>) -> Vec<Value> {
    let mut grouped: BTreeMap<&str, (String, bool, i64)> = BTreeMap::new();
    for s in sessions {
        for (id, m) in &s.per_user {
            let e = grouped.entry(id.as_str()).or_insert((m.name.clone(), m.has_image, 0));
            e.2 += m.duration_s;
        }
    }
    let mut out: Vec<Value> = totals
        .iter()
        .map(|(id, (name, img, total))| {
            let together = grouped.get(id.as_str()).map(|g| g.2).unwrap_or(0);
            let total = (*total).max(together);
            let share = if total > 0 { (together as f64 / total as f64 * 1000.0).round() / 1000.0 } else { 0.0 };
            json!({ "user_id": id, "user_name": name, "has_image": img, "together_s": together, "alone_s": total - together, "total_s": total, "share": share })
        })
        .chain(grouped.iter().filter(|(id, _)| !totals.contains_key(**id)).map(|(id, (name, img, t))| {
            json!({ "user_id": id, "user_name": name, "has_image": img, "together_s": t, "alone_s": 0, "total_s": t, "share": 1.0 })
        }))
        .collect();
    out.sort_by(|a, b| b["share"].as_f64().partial_cmp(&a["share"].as_f64()).unwrap_or(std::cmp::Ordering::Equal).then_with(|| b["together_s"].as_i64().cmp(&a["together_s"].as_i64())));
    out
}

/// The groups as sets of members (what the dashboard card has always shown), most time together first, at most eight.
pub fn companions(sessions: &[Session]) -> Vec<Value> {
    let mut acc: HashMap<Vec<String>, (Vec<Value>, i64, i64, i64)> = HashMap::new();
    for s in sessions {
        let key: Vec<String> = s.per_user.keys().cloned().collect();
        let c = acc.entry(key).or_insert_with(|| (s.per_user.iter().map(|(id, m)| Session::member_json(id, m)).collect(), 0, 0, 0));
        c.1 += 1;
        c.2 += s.together_s();
        c.3 = c.3.max(s.started_at);
    }
    let mut out: Vec<Value> = acc.into_values().map(|(members, n, t, last)| json!({ "members": members, "sessions": n, "together_s": t, "last_at": last })).collect();
    out.sort_by_key(|c| std::cmp::Reverse(c["together_s"].as_i64().unwrap_or(0)));
    out.truncate(8);
    out
}

/// The titles watched together most, at most eight.
pub fn titles(sessions: &[Session]) -> Vec<Value> {
    let mut acc: HashMap<String, (String, i64, i64)> = HashMap::new();
    for s in sessions {
        let t = acc.entry(s.title_id.clone()).or_insert((s.title_name.clone(), 0, 0));
        t.1 += 1;
        t.2 += s.together_s();
    }
    let mut out: Vec<Value> = acc.into_iter().map(|(id, (name, n, t))| json!({ "id": id, "name": name, "image_item_id": id, "sessions": n, "together_s": t })).collect();
    out.sort_by_key(|c| std::cmp::Reverse(c["together_s"].as_i64().unwrap_or(0)));
    out.truncate(8);
    out
}

/// The newest sessions, ten of them, each with its members and how long each stayed.
pub fn recent(sessions: &[Session]) -> Vec<Value> {
    let mut list: Vec<&Session> = sessions.iter().collect();
    list.sort_by_key(|s| std::cmp::Reverse(s.started_at));
    list.into_iter()
        .take(10)
        .map(|s| {
            let mut v = s.item.clone();
            v["group_id"] = json!(s.group_id);
            v["started_at"] = json!(s.started_at);
            v["together_s"] = json!(s.together_s());
            v["members"] = json!(s.per_user.iter().map(|(id, m)| json!({ "user_id": id, "user_name": m.name, "has_image": m.has_image, "duration_s": m.duration_s })).collect::<Vec<_>>());
            v
        })
        .collect()
}

/// Everything each scoped person watched in a window: user id → (name, has_image, seconds).
fn watch_totals(c: &Connection, cond: &crate::stats::Cond) -> Result<BTreeMap<String, (String, bool, i64)>> {
    let mut stmt = c.prepare(&format!(
        "SELECT p.user_id, COALESCE(u.name, p.user_name), (u.image_tag IS NOT NULL), COALESCE(SUM(p.duration_s), 0)
         FROM visible_playbacks p LEFT JOIN users u ON u.id = p.user_id {} GROUP BY p.user_id",
        cond.sql()
    ))?;
    let rows = stmt.query_map(params_from_iter(cond.args.iter()), |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The scoped people's time inside group sessions, and their time overall: what the share is made of.
fn share_of(sessions: &[Session], scoped: &[String], totals: &BTreeMap<String, (String, bool, i64)>) -> (i64, i64, Value) {
    let grouped: i64 = sessions.iter().flat_map(|s| s.per_user.iter()).filter(|(id, _)| scoped.is_empty() || scoped.contains(id)).map(|(_, m)| m.duration_s).sum();
    let watch: i64 = totals.values().map(|t| t.2).sum::<i64>().max(grouped);
    let share = if watch > 0 { json!(((grouped as f64 / watch as f64) * 1000.0).round() / 1000.0) } else { Value::Null };
    (grouped, watch, share)
}

fn pair_json(p: &Pair) -> Value {
    let person = |x: &Person| json!({ "user_id": x.id, "user_name": x.name, "has_image": x.has_image });
    json!({
        "members": [person(&p.a), person(&p.b)], "sessions": p.sessions, "together_s": p.together_s, "last_at": p.last_at,
        "top_title": p.top_title.as_ref().map(|(id, name, n)| json!({ "id": id, "name": name, "image_item_id": id, "sessions": n })),
    })
}

/// What the Together page, the dashboard card and the profile card read, from one call: the lists the
/// cards always had, plus the pairs, a gap-free series of time together against time alone, each
/// person's share, and the same window right before for the deltas.
pub(crate) fn answer(c: &Connection, scope: &Scope) -> Result<Value> {
    // Without "see everyone", the groups as the caller's own plays met them.
    let read = |w: &Window| if scope.perms.see_everyone { sessions_for(c, w, scope.library_id.as_deref(), &scope.user_ids) } else { sessions_met_by(c, w, scope.library_id.as_deref(), &scope.user_ids) };
    let sessions = read(&Window { since: scope.since, until: None })?;
    let people_seen: BTreeSet<&str> = sessions.iter().flat_map(|s| s.per_user.keys().map(String::as_str)).collect();
    let cond = scope.cond();
    let totals = watch_totals(c, &cond)?;
    let (_, watch_s, share) = share_of(&sessions, &scope.user_ids, &totals);

    // The series: `daily` gives the grid and everything watched per bucket; the sessions give the time together.
    let (template, bucket) = crate::stats::daily(c, scope, &cond)?;
    let mut days = crate::stats::LocalDays::for_bucket(c, bucket)?;
    let buckets = per_bucket(&sessions, &scope.user_ids, |t| Ok(days.of(t)?.to_string()))?;
    let series: Vec<Value> = template
        .iter()
        .map(|d| {
            let date = d["date"].as_str().unwrap_or_default();
            let (t, g) = buckets.get(date).copied().unwrap_or((0, 0));
            json!({ "date": date, "together_s": t, "alone_s": (d["watch_s"].as_i64().unwrap_or(0) - g).max(0) })
        })
        .collect();

    let pairs_json: Vec<Value> = pairs(&sessions, &scope.user_ids).iter().take(20).map(pair_json).collect();
    // Without "see everyone" the scope is the caller alone, and so is this list: companions' names are
    // theirs to see, companions' time alone is not.
    let people: Vec<Value> = people_shares(&sessions, &totals)
        .into_iter()
        .filter(|p| scope.user_ids.is_empty() || p["user_id"].as_str().is_some_and(|id| scope.user_ids.iter().any(|u| u == id)))
        .collect();

    let previous = match (scope.since, scope.before, scope.previous_cond()) {
        (Some(since), Some(began), Some(pcond)) => {
            let before = read(&Window { since: Some(began), until: Some(since) })?;
            let ptotals = watch_totals(c, &pcond)?;
            let (_, _, pshare) = share_of(&before, &scope.user_ids, &ptotals);
            let ppeople: BTreeSet<&str> = before.iter().flat_map(|s| s.per_user.keys().map(String::as_str)).collect();
            json!({ "sessions": before.len(), "together_s": before.iter().map(|s| s.together_for(&scope.user_ids)).sum::<i64>(), "people": ppeople.len(), "share": pshare })
        }
        _ => Value::Null,
    };

    Ok(json!({
        "totals": {
            "sessions": sessions.len(),
            "together_s": sessions.iter().map(|s| s.together_for(&scope.user_ids)).sum::<i64>(),
            "person_s": sessions.iter().map(Session::person_s).sum::<i64>(),
            "people": people_seen.len(),
            "watch_s": watch_s,
            "share": share,
        },
        "previous": previous, "bucket": bucket, "series": series, "pairs": pairs_json, "people": people,
        "companions": companions(&sessions), "titles": titles(&sessions), "recent": recent(&sessions),
    }))
}

/// `GET /api/stats/groups`: who watches together, what, and for how long.
/// Without "see everyone" only groups the caller was part of are returned.
pub async fn groups(State(app): State<App>, user: AuthUser, Query(q): Query<FilterQuery>) -> ApiResult {
    let scope = Scope::new(&app, &user, &q);
    let out = app.db.call(move |c| answer(c, &scope.resolve(c)?)).await?;
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(id: i64, user: &str, start: i64, len: i64) -> Row {
        Row { id, user: user.into(), start, end: start + len, stop: None }
    }

    /// What `work` answered, and how many pairs the grouping looked at for it.
    fn pairs_looked_at<T>(work: impl FnOnce() -> T) -> (T, usize) {
        COMPARED.with(|c| c.set(0));
        let out = work();
        (out, COMPARED.with(std::cell::Cell::get))
    }

    // ---- the fold and what is read off it (2.0)

    fn play(gid: i64, user: &str, dur: i64, started: i64, title: &str) -> PlayRow {
        PlayRow { group_id: gid, user_id: user.into(), user_name: user.to_uppercase(), has_image: false, duration_s: dur, started_at: started, ended_at: started + dur,
                  item: json!({ "item_id": title, "item_name": title }), title_id: title.into(), title_name: title.into() }
    }

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for m in crate::db::MIGRATIONS {
            c.execute_batch(m).unwrap();
        }
        c
    }

    #[test]
    fn a_three_person_evening_counts_for_each_of_its_three_pairs() {
        // The card keyed companions by the exact set of members, so an evening of three counted for
        // none of its pairs. A pair's time together is the shorter of the two stays.
        let sessions = fold_sessions(vec![play(1, "a", 3000, 100, "Film"), play(1, "b", 2800, 105, "Film"), play(1, "c", 1200, 110, "Film")]);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].together_s(), 2800, "the session's own time together is the second-longest stay");
        let ps = pairs(&sessions, &[]);
        let key = |p: &Pair| (p.a.id.clone(), p.b.id.clone(), p.together_s);
        assert_eq!(ps.iter().map(key).collect::<Vec<_>>(), [("a".into(), "b".into(), 2800), ("a".into(), "c".into(), 1200), ("b".into(), "c".into(), 1200)]);
        assert!(ps.iter().all(|p| p.sessions == 1));
    }

    #[test]
    fn a_sessions_time_together_lands_on_the_day_it_started() {
        // Started just before midnight and running past it: the whole of it belongs to the day it began.
        let sessions = fold_sessions(vec![play(1, "a", 3000, 86_399, "Film"), play(1, "b", 2500, 86_400 + 30, "Film")]);
        assert_eq!(sessions[0].started_at, 86_399, "a session starts when its first member did");
        let buckets = per_bucket(&sessions, &[], |t| Ok(format!("d{}", t / 86_400))).unwrap();
        assert_eq!(buckets.get("d0"), Some(&(2500, 5500)), "time together, and everything the people in it watched");
        assert!(!buckets.contains_key("d1"));
        // Scoped to one person, the grouped watch is that person's alone.
        let mine = per_bucket(&sessions, &["a".into()], |t| Ok(format!("d{}", t / 86_400))).unwrap();
        assert_eq!(mine.get("d0"), Some(&(2500, 3000)));
    }

    /// Scoped to one person, time together is theirs: at most their own stay, as the recap and the pairs
    /// count it. The session's second-longest stay put 3,000 s in company on the day of somebody who
    /// watched 600, more than they watched at all.
    #[test]
    fn scoped_to_one_person_time_together_is_never_more_than_they_stayed() {
        let sessions = fold_sessions(vec![play(1, "a", 3600, 0, "Film"), play(1, "b", 3000, 5, "Film"), play(1, "c", 600, 9, "Film")]);
        let day = |t: i64| Ok(format!("d{}", t / 86_400));
        assert_eq!(per_bucket(&sessions, &["c".into()], day).unwrap().get("d0"), Some(&(600, 600)));
        assert_eq!(per_bucket(&sessions, &["b".into()], day).unwrap().get("d0"), Some(&(3000, 3000)));
        assert_eq!(per_bucket(&sessions, &[], day).unwrap().get("d0").map(|b| b.0), Some(3000), "everybody: the second-longest stay, as before");
        assert_eq!(sessions[0].together_for(&["c".into()]), 600);
    }

    #[test]
    fn alone_is_what_was_watched_outside_a_group() {
        let sessions = fold_sessions(vec![play(1, "a", 3000, 100, "Film"), play(1, "b", 2500, 105, "Film")]);
        let mut totals = BTreeMap::new();
        totals.insert("a".to_string(), ("A".to_string(), false, 10_000));
        totals.insert("b".to_string(), ("B".to_string(), true, 2_500));
        totals.insert("c".to_string(), ("C".to_string(), false, 400));
        let people = people_shares(&sessions, &totals);
        let of = |id: &str| people.iter().find(|p| p["user_id"] == id).cloned().unwrap();
        assert_eq!((of("a")["together_s"].as_i64(), of("a")["alone_s"].as_i64(), of("a")["share"].as_f64()), (Some(3000), Some(7000), Some(0.3)));
        assert_eq!((of("b")["alone_s"].as_i64(), of("b")["share"].as_f64(), of("b")["has_image"].as_bool()), (Some(0), Some(1.0), Some(true)));
        assert_eq!((of("c")["together_s"].as_i64(), of("c")["share"].as_f64()), (Some(0), Some(0.0)), "never in a group");
        assert!(people[0]["share"].as_f64() >= people[1]["share"].as_f64(), "most together first");
    }

    #[test]
    fn without_see_everyone_only_pairs_with_the_caller_are_answered() {
        let sessions = fold_sessions(vec![play(1, "a", 3000, 100, "X"), play(1, "b", 2500, 105, "X"), play(2, "c", 900, 5000, "Y"), play(2, "d", 900, 5001, "Y")]);
        let mine = pairs(&sessions, &["a".into()]);
        assert_eq!(mine.len(), 1);
        assert_eq!((mine[0].a.id.as_str(), mine[0].b.id.as_str()), ("a", "b"));
        assert_eq!(pairs(&sessions, &[]).len(), 2, "unscoped, every pair");
        // And from the database: the whole of a's group comes back, and nothing of c and d's.
        let c = conn();
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, group_id) VALUES
               (1, 'live', 'a', 'A', 'x', 'X', 'Movie', 100, 3100, 3000, 1), (2, 'live', 'b', 'B', 'x', 'X', 'Movie', 105, 2605, 2500, 1),
               (3, 'live', 'c', 'C', 'y', 'Y', 'Movie', 5000, 5900, 900, 3), (4, 'live', 'd', 'D', 'y', 'Y', 'Movie', 5001, 5901, 900, 3),
               (5, 'live', 'a', 'A', 'z', 'Z', 'Movie', 9000, 9900, 900, NULL);",
        )
        .unwrap();
        let s = sessions_for(&c, &Window { since: None, until: None }, None, &["a".into()]).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].per_user.keys().cloned().collect::<Vec<_>>(), ["a", "b"], "b is in a's group, so b is answered");
        assert_eq!(sessions_for(&c, &Window { since: None, until: None }, None, &[]).unwrap().len(), 2);
    }

    /// Somebody who may see only themselves was handed the whole of every group they were in: people their own play never
    /// ran alongside (joined through a third), and each member's whole watch time rather than the time spent with them.
    /// They are told of those their play met, for as long as it met them.
    #[test]
    fn who_may_see_only_themselves_is_told_of_those_their_play_met_and_for_how_long() {
        let at = |gid: i64, user: &str, started: i64, ended: i64| PlayRow { ended_at: ended, ..play(gid, user, ended - started, started, "Film") };
        let rows = vec![
            at(1, "a", 1000, 2000), at(1, "b", 1010, 5000), at(1, "c", 3000, 6000),
            at(2, "a", 9000, 12000), at(2, "d", 11_940, 15_000),
        ];
        let sessions = fold_sessions(met_by(rows, &["a".into()]));
        assert_eq!(sessions.len(), 1, "a met d for a minute: no evening together");
        let s = &sessions[0];
        assert_eq!(s.per_user.keys().cloned().collect::<Vec<_>>(), ["a", "b"], "c never met a's play");
        assert_eq!(s.per_user["b"].duration_s, 990, "b's time with a, not b's whole play");
        assert_eq!(s.per_user["a"].duration_s, 1000);
    }

    #[test]
    fn the_previous_window_is_the_same_length_right_before() {
        // `until` is what makes a window of the past: the recap asks for one year, the page for the
        // window before this one. A session belongs to the window its start is in.
        let c = conn();
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, group_id) VALUES
               (1, 'live', 'a', 'A', 'x', 'X', 'Movie', 900, 3000, 2100, 1), (2, 'live', 'b', 'B', 'x', 'X', 'Movie', 905, 3000, 2095, 1),
               (3, 'live', 'a', 'A', 'y', 'Y', 'Movie', 1010, 3000, 1990, 3), (4, 'live', 'b', 'B', 'y', 'Y', 'Movie', 1012, 3000, 1988, 3),
               (5, 'live', 'a', 'A', 'z', 'Z', 'Movie', 1000 + 7 * 86400 + 5, 700000, 1000, 5), (6, 'live', 'b', 'B', 'z', 'Z', 'Movie', 1000 + 7 * 86400 + 9, 700000, 1000, 5);",
        )
        .unwrap();
        let w = Window { since: Some(1000), until: Some(1000 + 7 * 86400) };
        let s = sessions_for(&c, &w, None, &[]).unwrap();
        assert_eq!(s.iter().map(|x| x.title_id.as_str()).collect::<Vec<_>>(), ["y"]);
        let year = sessions_for(&c, &Window { since: Some(0), until: Some(31_536_000) }, None, &["a".into()]).unwrap();
        assert_eq!(year.len(), 3, "the recap: one person, one year");
    }

    /// A session belongs whole to the window it started in: alice pressed play ten seconds before midnight
    /// on New Year's Eve and bob ten seconds after, and the new year held a session of bob alone (one more
    /// evening with nobody) while the old year held alice alone.
    #[test]
    fn a_session_across_the_edge_of_a_window_is_the_first_windows_and_whole() {
        let c = conn();
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, group_id) VALUES
               (1, 'live', 'a', 'A', 'x', 'X', 'Movie', 990, 4000, 3000, 1), (2, 'live', 'b', 'B', 'x', 'X', 'Movie', 1010, 4000, 2990, 1);",
        )
        .unwrap();
        let old = sessions_for(&c, &Window { since: Some(0), until: Some(1000) }, None, &[]).unwrap();
        assert_eq!(old.iter().map(|s| s.per_user.len()).collect::<Vec<_>>(), [2], "the window it started in has all of it");
        assert!(sessions_for(&c, &Window { since: Some(1000), until: Some(2000) }, None, &[]).unwrap().is_empty(), "and the next has none of it");
        assert!(sessions_for(&c, &Window { since: Some(1000), until: None }, None, &["b".into()]).unwrap().is_empty(), "not even for bob");
    }

    #[test]
    fn a_pair_remembers_when_it_last_watched_and_what_it_watches_most() {
        let sessions = fold_sessions(vec![
            play(1, "a", 3000, 1000, "X"), play(1, "b", 3000, 1001, "X"),
            play(3, "a", 3000, 3000, "Y"), play(3, "b", 2000, 3001, "Y"),
            play(5, "a", 3000, 5000, "X"), play(5, "b", 1000, 5002, "X"),
        ]);
        let ps = pairs(&sessions, &[]);
        assert_eq!(ps.len(), 1);
        let p = &ps[0];
        assert_eq!((p.sessions, p.together_s, p.last_at), (3, 3000 + 2000 + 1000, 5000));
        assert_eq!(p.top_title.as_ref().map(|t| (t.0.as_str(), t.1.as_str(), t.2)), Some(("X", "X", 2)));
    }

    #[test]
    fn the_answer_keeps_the_keys_the_cards_already_read() {
        let sessions = fold_sessions(vec![play(1, "a", 3000, 1000, "X"), play(1, "b", 2500, 1001, "X")]);
        let comps = companions(&sessions);
        assert_eq!(comps[0]["members"].as_array().unwrap().len(), 2);
        assert_eq!((comps[0]["sessions"].as_i64(), comps[0]["together_s"].as_i64(), comps[0]["last_at"].as_i64()), (Some(1), Some(2500), Some(1000)));
        let ts = titles(&sessions);
        assert_eq!((ts[0]["id"].as_str(), ts[0]["sessions"].as_i64(), ts[0]["together_s"].as_i64()), (Some("X"), Some(1), Some(2500)));
        let rc = recent(&sessions);
        assert_eq!((rc[0]["started_at"].as_i64(), rc[0]["together_s"].as_i64(), rc[0]["members"].as_array().unwrap().len()), (Some(1000), Some(2500), 2));
        assert_eq!(rc[0]["members"][0]["duration_s"], 3000);
    }

    #[test]
    fn the_page_is_answered_pairs_a_series_people_and_the_window_before() {
        // Everything the Together page draws, from one call: the old keys, the pairs, a gap-free
        // series of time together against time alone, each person's share, and the window before.
        let c = conn();
        let since: i64 = c.query_row("SELECT CAST(strftime('%s', date('now', 'localtime', '-6 days'), 'utc') AS INTEGER)", [], |r| r.get(0)).unwrap();
        let (now_ish, before) = (since + 3600, since - 3600);
        c.execute_batch(&format!(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, group_id) VALUES
               (1, 'live', 'a', 'A', 'x', 'X', 'Movie', {now_ish}, {}, 3000, 1), (2, 'live', 'b', 'B', 'x', 'X', 'Movie', {}, {}, 2500, 1),
               (3, 'live', 'a', 'A', 'z', 'Z', 'Movie', {}, {}, 1000, NULL),
               (4, 'live', 'a', 'A', 'y', 'Y', 'Movie', {before}, {}, 900, 4), (5, 'live', 'c', 'C', 'y', 'Y', 'Movie', {}, {}, 800, 4);",
            now_ish + 3000, now_ish + 5, now_ish + 2505, now_ish + 7200, now_ish + 8200, before + 900, before + 2, before + 802
        ))
        .unwrap();
        let scope = Scope { days: 7, since: Some(since), before: Some(since - 7 * 86_400), user_ids: vec![], library_id: None, min_play_s: 0, perms: crate::auth::Perms::ALL, access: crate::access::Access::everything(), viewer: None };
        let a = answer(&c, &scope).unwrap();
        assert_eq!((a["totals"]["sessions"].as_i64(), a["totals"]["together_s"].as_i64(), a["totals"]["watch_s"].as_i64()), (Some(1), Some(2500), Some(6500)));
        assert_eq!(a["totals"]["share"], ((5500.0 / 6500.0) * 1000.0f64).round() / 1000.0);
        assert_eq!(a["bucket"], "day");
        let series = a["series"].as_array().unwrap();
        assert_eq!(series.len(), 7, "one entry per day of the window, gaps included");
        assert_eq!((series[0]["together_s"].as_i64(), series[0]["alone_s"].as_i64()), (Some(2500), Some(1000)), "a's solo play is the only time alone that day");
        assert!(series[1..].iter().all(|d| d["together_s"] == 0 && d["alone_s"] == 0));
        assert_eq!(a["pairs"].as_array().unwrap().len(), 1);
        assert_eq!(a["pairs"][0]["members"].as_array().unwrap().len(), 2);
        assert_eq!(a["pairs"][0]["top_title"]["name"], "X");
        let people = a["people"].as_array().unwrap();
        assert_eq!(people.len(), 2);
        assert_eq!(a["previous"]["sessions"], 1, "the week before had one evening");
        assert_eq!(a["previous"]["together_s"], 800);
        assert!(a["companions"].is_array() && a["titles"].is_array() && a["recent"].is_array());
        // All time: no window before.
        let all = answer(&c, &Scope { days: 0, since: None, ..scope }).unwrap();
        assert!(all["previous"].is_null());
        assert_eq!(all["totals"]["sessions"], 2);
    }

    /// The series asked SQLite for the local day of every evening together, one statement a session. It asks as the
    /// streams at once do ("Stats layer" 4): once for each quarter hour the evenings began in.
    #[test]
    fn the_together_series_asks_for_a_local_day_once_a_quarter_hour() {
        let c = conn();
        let since: i64 = c.query_row("SELECT CAST(strftime('%s', date('now', 'localtime', '-6 days'), 'utc') AS INTEGER)", [], |r| r.get(0)).unwrap();
        // Sixty evenings of two, twenty seconds apart from an hour into the window: two quarter hours of them.
        for k in 0..60 {
            let at = since + 3600 + k * 20;
            c.execute(
                "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, group_id) VALUES
                   (?1, 'live', 'a', 'A', ?3, 'X', 'Movie', ?4, ?4 + 600, 600, ?1), (?2, 'live', 'b', 'B', ?3, 'X', 'Movie', ?4, ?4 + 600, 600, ?1)",
                params![2 * k + 1, 2 * k + 2, format!("film{k}"), at],
            )
            .unwrap();
        }
        let scope = Scope { days: 7, since: Some(since), before: Some(since - 7 * 86_400), user_ids: vec![], library_id: None, min_play_s: 0, perms: crate::auth::Perms::ALL, access: crate::access::Access::everything(), viewer: None };
        crate::stats::DAYS_ASKED.with(|n| n.set(0));
        let a = answer(&c, &scope).unwrap();
        assert_eq!((a["totals"]["sessions"].as_i64(), a["series"][0]["together_s"].as_i64()), (Some(60), Some(60 * 600)));
        assert_eq!(crate::stats::DAYS_ASKED.with(std::cell::Cell::get), 2, "local days asked for sixty evenings in two quarter hours");
    }

    /// One person keeping a title playing in rotation (a new four-minute play every minute) started with everyone who
    /// played it meanwhile, and was grouped with each of them: names, starts and whole watch times of strangers. Somebody
    /// with more than one play overlapping a group is looking, not watching, and is left out of it.
    #[test]
    fn plays_in_rotation_put_nobody_into_a_group() {
        let mut rows: Vec<Row> = (0..60).map(|k| r(k + 1, "sam", k * 60, 240)).collect();
        rows.push(r(100, "priya", 1234, 5400));
        rows.sort_by_key(|x| (x.start, x.id));
        assert_eq!(cluster(&rows, 60), vec![], "priya was grouped with somebody playing the title over and over");
        // Spaced so that only one start falls within the window of hers, the plays still overlap one another.
        let mut rows: Vec<Row> = (0..30).map(|k| r(k + 1, "sam", k * 150, 300)).collect();
        rows.push(r(100, "priya", 1234, 5400));
        rows.sort_by_key(|x| (x.start, x.id));
        assert_eq!(cluster(&rows, 60), vec![]);
        // What was left out is that evening, not the person: a week on, sam and priya watch it together.
        rows.extend([r(200, "sam", 604_800, 5400), r(201, "priya", 604_810, 5400)]);
        assert_eq!(cluster(&rows, 60), vec![(200, 200), (201, 200)]);
        // A real evening keeps its group, and somebody who played the title once, earlier, does not undo it.
        let rows = vec![r(1, "a", 0, 600), r(2, "a", 5000, 1500), r(3, "b", 5004, 1500)];
        assert_eq!(cluster(&rows, 60), vec![(2, 2), (3, 2)]);
    }

    /// The spans the first round of `cluster` finds somebody looking in.
    fn spans_of(rows: &[Row]) -> Vec<(&str, i64, i64)> {
        let (mut of, grouped) = link(rows, 60, &vec![false; rows.len()]);
        let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
        for k in (0..rows.len()).filter(|&k| grouped[k]) {
            members.entry(root(&mut of, k)).or_default().push(k);
        }
        looking(rows, members.values())
    }

    /// Who is left out of a group was found by comparing every play with every span somebody was looking in; it is
    /// looked up by person now, and the answer is the same: over the plays in rotation, and over a few thousand invented
    /// plays and spans on a small clock, where starts and ends meet exactly as often as they miss.
    #[test]
    fn who_is_left_out_is_the_same_by_lookup_as_by_comparing_every_span() {
        let by_every_span = |row: &Row, spans: &[(&str, i64, i64)]| spans.iter().any(|&(who, from, to)| row.user == who && row.start < to && row.end > from);
        let same = |rows: &[Row], spans: &[(&str, i64, i64)]| {
            let lookers = Lookers::new(spans);
            for row in rows {
                assert_eq!(lookers.has(row), by_every_span(row, spans), "{} from {} to {} among {spans:?}", row.user, row.start, row.end);
            }
        };
        let rotation = |every: i64, len: i64, n: i64| {
            let mut rows: Vec<Row> = (0..n).map(|k| r(k + 1, "sam", k * every, len)).collect();
            rows.push(r(100, "priya", 1234, 5400));
            rows.sort_by_key(|x| (x.start, x.id));
            rows
        };
        let mut left_out = 0;
        for mut rows in [rotation(60, 240, 60), rotation(150, 300, 30)] {
            rows.extend([r(200, "sam", 604_800, 5400), r(201, "priya", 604_810, 5400)]);
            let spans = spans_of(&rows);
            left_out += rows.iter().filter(|row| by_every_span(row, &spans)).count();
            same(&rows, &spans);
        }
        assert!(left_out > 60, "the plays in rotation were to be left out: {left_out}");
        // Invented: three people, spans and plays of up to 40 seconds on a clock of 200.
        let mut seed = 20_261_216u64;
        let mut next = |below: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) % below) as i64
        };
        let people = ["alice", "bob", "carol"];
        for spans_made in [0, 1, 2, 7, 60, 400] {
            let spans: Vec<(&str, i64, i64)> = (0..spans_made).map(|_| (people[next(2) as usize], next(200), next(40))).map(|(who, from, len)| (who, from, from + len)).collect();
            let rows: Vec<Row> = (0..1_000).map(|id| (id, people[next(3) as usize], next(200), next(40))).map(|(id, who, start, len)| r(id, who, start, len)).collect();
            same(&rows, &spans);
        }
    }

    /// Two people each keeping a title in rotation, a new play every 70 seconds: every pair of plays is a group of its
    /// own, and both are looking in every one. Each play was then compared with every such span, of anybody: 4,000 plays
    /// against 4,000 spans, at every end of a play of that title. A play is looked up among its own person's spans.
    #[test]
    fn who_is_looking_is_looked_up_by_person_not_compared_with_every_span() {
        let mut rows: Vec<Row> = (0..2_000).flat_map(|i| [r(2 * i, "sam", 70 * i, 200), r(2 * i + 1, "priya", 70 * i + 1, 200)]).collect();
        rows.sort_by_key(|x| (x.start, x.id));
        let (groups, pairs) = pairs_looked_at(|| cluster(&rows, 60));
        assert_eq!(groups, vec![], "nobody was watching with anybody");
        assert!(pairs <= 100 * rows.len(), "{pairs} pairs looked at for {} plays", rows.len());
    }

    #[test]
    fn people_starting_together_form_a_group() {
        // a and b press play 4 s apart, c joins 40 s later; d watches the same thing an hour on.
        let rows = vec![r(1, "a", 0, 1500), r(2, "b", 4, 1500), r(3, "c", 44, 1400), r(4, "d", 3600, 1500)];
        assert_eq!(cluster(&rows, 60), vec![(1, 1), (2, 1), (3, 1)]);
        assert_eq!(cluster(&rows, 5), vec![(1, 1), (2, 1)], "a tight window loses the late joiner");
    }

    /// A position anybody may seek to and a title anybody may play: matching by position alone told someone who may only
    /// see themselves who was watching any title right now, and about where, by playing it from many devices or seeking
    /// along it. For them (`group_seen_alone`) a companion is somebody who started with them, and nobody when they have
    /// the title playing more than once.
    #[test]
    fn who_may_see_only_themselves_is_told_of_companions_who_started_with_them() {
        let s = |user: &str, pos: i64, started: i64| json!({ "user_id": user, "user_name": user, "item_id": "ep", "position_s": pos, "started_at": started });
        let mut live = vec![s("mallory", 902, 9000), s("bob", 905, 5400), s("carol", 10, 9010)];
        mark_live(&mut live, 60);
        assert_eq!(live[0]["group"]["size"], 3, "everyone's view is as before");
        assert_eq!(live[0]["group_seen_alone"]["with"], json!([{ "user_id": "carol", "user_name": "carol" }]));
        let mut probing = vec![s("mallory", 902, 9000), s("mallory", 1200, 9005), s("carol", 10, 9010)];
        mark_live(&mut probing, 60);
        assert!(probing[0]["group_seen_alone"].is_null() && probing[1]["group_seen_alone"].is_null(), "two streams of the title named a companion");
        assert_eq!(probing[2]["group_seen_alone"]["size"], 2, "carol started with mallory, and is told of one person");
    }

    /// Playing a title from one device after another kept "playing it once" at every moment, and each new play started
    /// with whoever had just pressed play. Somebody whose play of the title ended within the window before this one began
    /// (`replayed`) is looking, not watching: they are told of nobody, and nobody who may see only themselves is told of them.
    #[test]
    fn who_keeps_restarting_a_title_names_nobody_and_is_named_to_nobody() {
        let s = |user: &str, started: i64| json!({ "user_id": user, "user_name": user, "item_id": "ep", "position_s": 10, "started_at": started });
        let mut live = vec![s("mallory", 9000), s("carol", 9010)];
        let replayed: HashSet<(String, String)> = [("mallory".to_string(), "ep".to_string())].into();
        mark_live_with(&mut live, 60, &replayed);
        assert!(live[0]["group_seen_alone"].is_null(), "{}", live[0]);
        assert!(live[1]["group_seen_alone"].is_null(), "carol was told of somebody only looking: {}", live[1]);
        assert_eq!(live[0]["group"]["size"], 2, "everyone's view is as before");
        assert!(live.iter().all(|l| l.get("replayed").is_none()));
    }

    #[test]
    fn a_play_that_ended_just_before_a_live_one_of_the_same_title_is_a_replay() {
        let c = conn();
        c.execute_batch(
            "INSERT INTO playbacks(id, source, active, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
               (1, 'live', 0, 'mallory', 'mallory', 'ep', 'Pilot', 'Episode', 8700, 8990, 290),
               (2, 'live', 1, 'mallory', 'mallory', 'ep', 'Pilot', 'Episode', 9000, 9100, 100),
               (3, 'live', 0, 'carol', 'carol', 'ep', 'Pilot', 'Episode', 1000, 2000, 1000),
               (4, 'live', 1, 'carol', 'carol', 'ep', 'Pilot', 'Episode', 9010, 9100, 90);",
        )
        .unwrap();
        let s = |user: &str, started: i64| json!({ "user_id": user, "item_id": "ep", "started_at": started });
        let got = replayed(&c, &[s("mallory", 9000), s("carol", 9010)], 60).unwrap();
        assert_eq!(got, [("mallory".to_string(), "ep".to_string())].into(), "carol's play ended hours before");
        assert!(replayed(&c, &[s("mallory", 9000)], 60).unwrap().is_empty(), "nobody to be told of: nothing is read");
    }

    /// The collector writes every stream's person, and the list is JSON all the same: a stream with a title and no
    /// person in it was looked up among the people on that title, where its title had nobody, and that was a panic.
    #[test]
    fn a_stream_without_a_person_is_no_replay_and_no_panic() {
        let c = conn();
        let nobody = json!({ "item_id": "ep", "started_at": 9000 });
        assert!(replayed(&c, std::slice::from_ref(&nobody), 60).unwrap().is_empty());
        let s = |user: &str, started: i64| json!({ "user_id": user, "item_id": "ep", "started_at": started });
        assert!(replayed(&c, &[nobody.clone(), json!({ "user_id": 7, "item_id": "other", "started_at": 9000 }), s("mallory", 9000)], 60).unwrap().is_empty());
        // Beside two people on the title it is still nobody's, and they are still read.
        c.execute_batch("INSERT INTO playbacks(id, source, active, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES (1, 'live', 0, 'mallory', 'mallory', 'ep', 'Pilot', 'Episode', 8700, 8990, 290)").unwrap();
        let got = replayed(&c, &[nobody, s("mallory", 9000), s("carol", 9010)], 60).unwrap();
        assert_eq!(got, [("mallory".to_string(), "ep".to_string())].into());
    }

    #[test]
    fn live_streams_at_the_same_spot_are_a_group() {
        let s = |user: &str, item: &str, pos: i64, started: i64| json!({ "user_id": user, "user_name": user, "item_id": item, "position_s": pos, "started_at": started });
        // a and b: same episode, same position, though FinStats noticed them minutes apart (it restarted).
        // c: same episode, far behind, started long before. d: something else at the same position.
        let mut live = vec![s("a", "ep", 902, 5000), s("b", "ep", 905, 5400), s("c", "ep", 120, 1000), s("d", "other", 902, 5000), s("a", "ep", 903, 5001)];
        mark_live(&mut live, 60);
        assert_eq!(live[0]["group"]["size"], 2);
        assert_eq!(live[0]["group"]["with"][0]["user_name"], "b");
        assert_eq!(live[1]["group"]["with"].as_array().unwrap().len(), 1, "a on two devices is still one person");
        assert!(live[2]["group"].is_null() && live[3]["group"].is_null());
    }

    #[test]
    fn a_crowd_is_paired_within_each_title_only_and_named_briefly() {
        // 10,000 streams of four titles, all started in the same minute. The now-playing list compared every stream
        // with every other and gave each one every companion by name: 40 s at 10,000 streams, and at 25,000 no answer
        // after five minutes and 23.7 GB of memory. The size says how many; a few names say who. Held by the pairs
        // looked at (how long they take is measured on a real build, by the capacity stage of the QA suite).
        let mut live: Vec<Value> = (0..10_000)
            .map(|i| json!({ "user_id": format!("u{i}"), "user_name": format!("viewer{i}"), "item_id": format!("t{}", i % 4), "position_s": i % 3000, "started_at": 1000 + i % 30 }))
            .collect();
        let ((), pairs) = pairs_looked_at(|| mark_live(&mut live, 60));
        assert_eq!(pairs, 4 * 2_500 * 2_500, "a stream is compared with the streams of its own title, not with all 10,000");
        assert_eq!(live[0]["group"]["size"], 2500, "everybody on that title, and nobody on the others");
        let named = live[0]["group"]["with"].as_array().unwrap();
        assert_eq!(named.len(), COMPANIONS_NAMED);
        assert!(named.iter().all(|w| w["user_id"] != "u0"), "a stream is not its own companion");
    }

    #[test]
    fn a_start_regroups_only_the_titles_played_since_the_last_one() {
        // Every start regrouped the whole history (24 s on ten million plays), although a play ending groups its title
        // at once. What a start has to catch is only what the last run left behind: plays it was still recording when it
        // stopped, whose last save came after that run began. A new version or a new window still regroups everything.
        let mut c = conn();
        let group_of = |c: &Connection, id: i64| -> Option<i64> { c.query_row("SELECT group_id FROM playbacks WHERE id = ?1", [id], |r| r.get(0)).unwrap() };
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
               VALUES (1, 'live', 'a', 'a', 'film', 'Film', 'Movie', 1000, 2500, 1500), (2, 'live', 'b', 'b', 'film', 'Film', 'Movie', 1004, 2500, 1496);",
        )
        .unwrap();
        // Nothing recorded yet: everything.
        assert_eq!(regroup_at_start(&mut c, 60, 5000).unwrap(), Regrouped::Everything);
        assert_eq!(group_of(&c, 2), Some(1));
        // Recorded: a title nobody played since is not read again (its group is planted wrong to show it), and the
        // one played since is.
        c.execute_batch(
            "UPDATE playbacks SET group_id = NULL;
             INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
               VALUES (3, 'live', 'a', 'a', 'other', 'Other', 'Movie', 5500, 7000, 1500), (4, 'live', 'b', 'b', 'other', 'Other', 'Movie', 5502, 6900, 1398);",
        )
        .unwrap();
        assert_eq!(regroup_at_start(&mut c, 60, 8000).unwrap(), Regrouped::Titles(1));
        assert_eq!((group_of(&c, 2), group_of(&c, 4)), (None, Some(3)));
        // Another window, or another version of FinStats: everything again.
        assert_eq!(regroup_at_start(&mut c, 90, 9000).unwrap(), Regrouped::Everything);
        assert_eq!(group_of(&c, 2), Some(1));
        c.execute("UPDATE settings SET value = json_set(value, '$.version', '0.0.1') WHERE key = 'groups_detected'", []).unwrap();
        c.execute("UPDATE playbacks SET group_id = NULL", []).unwrap();
        assert_eq!(regroup_at_start(&mut c, 90, 9500).unwrap(), Regrouped::Everything);
        assert_eq!(group_of(&c, 2), Some(1));
        // Grouped by an older rule (a record that names none, as every one before the rule counted did): everything,
        // or a history grouped the old way keeps its old groups under the same version and window.
        c.execute("UPDATE settings SET value = json_remove(value, '$.rule') WHERE key = 'groups_detected'", []).unwrap();
        assert_eq!(regroup_at_start(&mut c, 90, 9800).unwrap(), Regrouped::Everything);
        assert_eq!(regroup_at_start(&mut c, 90, 9900).unwrap(), Regrouped::Titles(0));
    }

    #[test]
    fn detecting_groups_again_writes_nothing_when_nothing_changed() {
        // Every run set every grouped play's group to NULL and wrote it back: at start-up, after every import and each
        // time a play ended, the same rows again: on a history of millions, millions of writes that changed nothing.
        let mut c = conn();
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
               VALUES (1, 'live', 'a', 'a', 'film', 'Film', 'Movie', 1000, 2500, 1500), (2, 'live', 'b', 'b', 'film', 'Film', 'Movie', 1004, 2500, 1496),
                      (3, 'live', 'c', 'c', 'other', 'Other', 'Movie', 1000, 2500, 1500);",
        )
        .unwrap();
        assert_eq!(detect(&mut c, 60, None).unwrap(), 1);
        let before = c.total_changes();
        assert_eq!(detect(&mut c, 60, None).unwrap(), 1);
        assert_eq!(detect(&mut c, 60, Some("film")).unwrap(), 1);
        assert_eq!(c.total_changes() - before, 0, "unchanged groups were written again");
        // …while a real change still lands, both ways.
        c.execute_batch("INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
                           VALUES (4, 'live', 'd', 'd', 'other', 'Other', 'Movie', 1010, 2500, 1490);
                         UPDATE playbacks SET started_at = 9000, ended_at = 10500 WHERE id = 2;").unwrap();
        detect(&mut c, 60, None).unwrap();
        let groups: Vec<(i64, Option<i64>)> = c.prepare("SELECT id, group_id FROM playbacks ORDER BY id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(groups, vec![(1, None), (2, None), (3, Some(3)), (4, Some(3))]);
    }

    fn ends(id: i64, user: &str, start: i64, end: i64, stop: Option<i64>) -> Row {
        Row { id, user: user.into(), start, end, stop }
    }

    #[test]
    fn people_ending_together_at_the_same_place_form_a_group() {
        // SyncPlay: one presses play and waits paused at the start while the other joins four minutes later; from then
        // on every pause and seek lands on both. The starts are past any window, but the two end in the same second at
        // the same spot, which two people watching apart never do. A third ends then too, half an hour behind: not them.
        let rows = vec![ends(1, "a", 0, 16_000, Some(8700)), ends(2, "b", 232, 15_999, Some(8699)), ends(3, "c", 300, 16_000, Some(6900))];
        assert_eq!(cluster(&rows, 60), vec![(1, 1), (2, 1)]);
    }

    #[test]
    fn an_end_without_a_known_place_proves_nothing() {
        // An imported play keeps no position: ending at the same moment alone is a coincidence a busy evening makes.
        let rows = vec![ends(1, "a", 0, 16_000, Some(8700)), ends(2, "b", 900, 16_000, None)];
        assert!(cluster(&rows, 60).is_empty());
        // Ending at the same place but an hour apart is two evenings.
        let rows = vec![ends(1, "a", 0, 9_000, Some(8700)), ends(2, "b", 3600, 12_600, Some(8700))];
        assert!(cluster(&rows, 60).is_empty());
    }

    #[test]
    fn a_title_watched_in_sync_after_a_late_start_is_grouped_in_the_history() {
        let mut c = conn();
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, position_s)
               VALUES (1, 'live', 'a', 'a', 'film', 'Big Buck Bunny', 'Movie', 1000, 17000, 8700, 8700),
                      (2, 'live', 'b', 'b', 'film', 'Big Buck Bunny', 'Movie', 1232, 16999, 8650, 8699);",
        )
        .unwrap();
        assert_eq!(detect(&mut c, 60, Some("film")).unwrap(), 1);
        let groups: Vec<Option<i64>> = c.prepare("SELECT group_id FROM playbacks ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(groups, vec![Some(1), Some(1)]);
    }

    #[test]
    fn one_person_starting_plays_back_to_back_all_night_costs_next_to_nothing() {
        // Any Jellyfin user can report plays of one title a second apart from fresh device ids, every one of them long
        // enough to keep: one unbroken chain of starts. Comparing each play with every other in it took 5.9 s for 40,000
        // plays, and detection runs at every play's end, so the collector stopped recording for everyone. A play is
        // compared with those that start within the window after it and those that end within it, a second apart each.
        let rows: Vec<Row> = (0..50_000).map(|i| ends(i, "mallory", i, i + 180, Some(180))).collect();
        let (groups, pairs) = pairs_looked_at(|| cluster(&rows, 60));
        assert!(groups.is_empty());
        assert!(pairs <= 2 * 60 * rows.len(), "{pairs} pairs looked at for {} plays", rows.len());
    }

    /// The bound itself: a crowded minute. Four thousand plays of one title by two people, all starting and all ending
    /// within the window of one another, are each compared with at most `PEERS` that start after them and `PEERS` that
    /// end after them, where each was compared with every other.
    #[test]
    fn plays_starting_in_one_minute_are_each_compared_with_at_most_peers() {
        let n = 4_000;
        let rows: Vec<Row> = (0..n).map(|i| ends(i, if i % 2 == 0 { "alice" } else { "bob" }, i * 60 / n, i * 60 / n + 600, Some(600))).collect();
        let n = rows.len();
        let ((_, grouped), pairs) = pairs_looked_at(|| link(&rows, 60, &vec![false; n]));
        assert!(grouped.iter().all(|&g| g), "they are together all the same");
        assert!(pairs <= 2 * n * PEERS, "{pairs} pairs looked at for {n} plays");
        assert!(pairs > n * PEERS, "the minute was not crowded enough to reach the bound: {pairs} pairs");
    }

    /// And where a group's people are looked up: somebody with a long history of the title has at most `PEERS` of
    /// their plays read to see whether more than one overlaps the group.
    #[test]
    fn a_long_history_of_a_title_is_read_back_at_most_peers_plays_for_a_group() {
        let mut rows: Vec<Row> = (0..10_000).map(|i| r(i, "alice", i, 150)).collect();
        rows.extend([r(20_000, "alice", 50_000, 5400), r(20_001, "bob", 50_005, 5400)]);
        let evening = [vec![10_000, 10_001]];
        let (found, pairs) = pairs_looked_at(|| looking(&rows, evening.iter()));
        assert!(found.is_empty(), "alice played it once that evening");
        assert!(pairs <= 2 * PEERS, "{pairs} plays read");
        assert!(pairs > PEERS, "the history was not long enough to reach the bound: {pairs} plays");
        assert_eq!(cluster(&rows, 60), vec![(20_000, 20_000), (20_001, 20_000)]);
    }

    #[test]
    fn working_out_the_groups_holds_no_write_lock() {
        // Detection runs at every play's end, and it read and clustered a title's whole history inside an IMMEDIATE
        // transaction: however long that took, nobody's play could be recorded. Only writing what changed needs the lock.
        let dir = std::env::temp_dir().join(format!("finstats-groups-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::Db::open(&dir.join("finstats.db")).unwrap();
        let mut mine = db.conn().unwrap();
        mine.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
               VALUES (1, 'live', 'alice', 'alice', 'film', 'Big Buck Bunny', 'Movie', 1000, 5000, 4000),
                      (2, 'live', 'bob', 'bob', 'film', 'Big Buck Bunny', 'Movie', 1010, 5000, 3990);",
        )
        .unwrap();
        mine.busy_timeout(std::time::Duration::ZERO).unwrap();
        let mut other = db.conn().unwrap();
        let held = other.transaction().unwrap();
        let (changes, groups) = plan(&mine, 60, Some("film")).unwrap();
        assert_eq!((changes, groups), (vec![(1, Some(1)), (2, Some(1))], 1));
        held.commit().unwrap();
        assert_eq!(detect(&mut mine, 60, Some("film")).unwrap(), 1);
        drop((mine, other, db));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plays_back_to_back_do_not_chain_strangers_into_one_evening() {
        // Somebody keeps the title playing all evening, each play starting within the window of the last. Alice at
        // 20:00 and Bob at 21:30 each ran alongside one of those plays, and never alongside each other.
        let mut rows = vec![r(1, "alice", 0, 3600)];
        rows.extend((0..120).map(|k| r(10 + k, "mallory", k * 50, 600)));
        rows.push(r(1000, "bob", 5400, 3600));
        rows.sort_by_key(|x| (x.start, x.id));
        let got: HashMap<i64, i64> = cluster(&rows, 60).into_iter().collect();
        assert!(got.get(&1).is_none_or(|g| got.get(&1000) != Some(g)), "alice and bob were put in one group");
    }

    #[test]
    fn coincidences_and_solo_viewing_are_not_groups() {
        // Same person on two devices is not a group.
        assert!(cluster(&[r(1, "a", 0, 1500), r(2, "a", 3, 1500)], 60).is_empty());
        // Started together, but one of them left after a minute: never really together.
        assert!(cluster(&[r(1, "a", 0, 1500), r(2, "b", 2, 60)], 60).is_empty());
        // Somebody playing it twice while the others watch is left out, and the others are still together; the one who
        // bailed at once is not.
        let rows = vec![r(1, "a", 0, 900), r(2, "b", 3, 1500), r(3, "c", 5, 30), r(4, "d", 10, 1500), r(5, "a", 50, 600)];
        assert_eq!(cluster(&rows, 60), vec![(2, 2), (4, 2)]);
    }
}
