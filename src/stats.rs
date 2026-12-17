//! Read-only statistics endpoints. Everything here goes through [`Scope`], which is where
//! the time window, user/library filters and the "non-admins only see themselves" rule live.

use anyhow::{Context, Result};
use axum::Json;
use axum::extract::{Path, Query, State};
use crate::dates::{self, Date};
use jiff::ToSpan;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::auth::{AuthUser, Manager, ServerViewer};
use crate::capacity::sweep;
use crate::db::rusqlite::types::ValueRef;
use crate::db::rusqlite::{Connection, OptionalExtension, Row, params_from_iter};
use crate::db::{self, SqlValue};
use crate::media;
use crate::playback::{PLAY_FRAC, SEEN_AT, STOP_MEASURED, STOP_S};
use crate::state::{ApiError, ApiResult, App};

const BOOL_COLS: [&str; 12] = ["active", "is_admin", "is_disabled", "removed", "has_image", "item_exists", "last_item_exists", "has_backdrop", "is_local", "is_favorite", "is_actor", "is_director"];
const JSON_COLS: [&str; 7] = ["genres", "transcode", "studios", "provider_ids", "audio_languages", "subtitle_languages", "clients"];

// ---------------------------------------------------------------- plumbing

pub fn row_json(row: &Row) -> Map<String, Value> {
    let stmt = row.as_ref();
    let mut out = Map::new();
    for i in 0..stmt.column_count() {
        let name = stmt.column_name(i).unwrap_or("?").to_string();
        let v = match row.get_ref(i).unwrap_or(ValueRef::Null) {
            ValueRef::Null => Value::Null,
            ValueRef::Integer(n) if BOOL_COLS.contains(&name.as_str()) => Value::Bool(n != 0),
            ValueRef::Integer(n) => json!(n),
            ValueRef::Real(f) => json!(f),
            ValueRef::Text(t) => {
                let s = String::from_utf8_lossy(t);
                if JSON_COLS.contains(&name.as_str()) { serde_json::from_str(&s).unwrap_or(Value::Null) } else { Value::String(s.into_owned()) }
            }
            ValueRef::Blob(_) => Value::Null,
        };
        out.insert(name, v);
    }
    out
}

/// One page of a list, as the address asked for it and held to what a list gives: the one place a page number and a
/// page's size become a `LIMIT` and an `OFFSET`.
#[derive(Clone, Copy)]
pub(crate) struct Page {
    number: i64,
    size: i64,
}

impl Page {
    /// The furthest page there is: past the end of any list, and never so far that the offset overflows.
    const FURTHEST: i64 = 100_000;

    /// `page` is 1 when absent; `per_page` is `default` when absent and at most `max`. Neither is below 1.
    pub(crate) fn of(page: Option<i64>, per_page: Option<i64>, default: i64, max: i64) -> Page {
        Page { number: page.unwrap_or(1).clamp(1, Self::FURTHEST), size: per_page.unwrap_or(default).clamp(1, max) }
    }

    /// A page of a list whose pages are always `size` long.
    pub(crate) fn sized(page: i64, size: i64) -> Page {
        Self::of(Some(page), None, size, size)
    }

    /// Which page this is, from 1: what the answer says back.
    pub(crate) fn number(&self) -> i64 {
        self.number
    }

    /// How many rows it holds at most.
    pub(crate) fn limit(&self) -> i64 {
        self.size
    }

    /// How many rows come before it. Past the end is an empty page, never the first one again.
    pub(crate) fn offset(&self) -> i64 {
        (self.number - 1).saturating_mul(self.size)
    }
}

pub(crate) fn rows_json(conn: &Connection, sql: &str, args: &[SqlValue]) -> Result<Vec<Map<String, Value>>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params_from_iter(args.iter()), |r| Ok(row_json(r)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn one_json(conn: &Connection, sql: &str, args: &[SqlValue]) -> Result<Option<Map<String, Value>>> {
    Ok(conn.query_row(sql, params_from_iter(args.iter()), |r| Ok(row_json(r))).optional()?)
}

/// A local day as an address writes it: `2026-10-31`. Anything else is refused with the rest of the query.
#[derive(Debug, Clone, Copy)]
pub struct Day(pub Date);

impl<'de> Deserialize<'de> for Day {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        dates::day(&String::deserialize(d)?).map(Day).ok_or_else(|| serde::de::Error::custom("a day is written like 2026-10-31"))
    }
}

/// The days somebody picked, whole local ones, the first and the last included. One end alone leaves the other open.
#[derive(Debug, Clone, Copy)]
pub struct Span {
    pub from: Option<Date>,
    pub to: Option<Date>,
}

impl Span {
    /// `from` and `to` of an address; `None` when it names neither.
    pub fn asked(from: Option<Day>, to: Option<Day>) -> Option<Span> {
        (from.is_some() || to.is_some()).then(|| Span { from: from.map(|d| d.0), to: to.map(|d| d.0) })
    }

    /// Its first day (none: from the beginning) and its last, held to days there can be plays on: none after today, and no
    /// further back than `days` goes, so that no address draws a million empty columns. Two ends the other way round are
    /// the same span.
    fn held(self, today: Date) -> (Option<Date>, Date) {
        let hold = |d: Date| d.clamp(today - (MOST_DAYS - 1).days(), today);
        let last = self.to.map_or(today, hold);
        match self.from.map(hold) {
            Some(first) if first > last => (Some(last), first),
            first => (first, last),
        }
    }
}

/// The longest window `days` or a span may ask for: a hundred years.
const MOST_DAYS: i64 = 36_500;

#[derive(Debug, Deserialize, Default, Clone)]
pub struct FilterQuery {
    pub days: Option<i64>,
    pub from: Option<Day>,
    pub to: Option<Day>,
    pub user_id: Option<String>,
    pub library_id: Option<String>,
}

/// A WHERE clause under construction over `playbacks p`.
#[derive(Clone, Default)]
pub struct Cond {
    clauses: Vec<String>,
    pub(crate) args: Vec<SqlValue>,
}

impl Cond {
    pub fn add(&mut self, clause: &str, v: impl Into<SqlValue>) -> &mut Self {
        self.clauses.push(clause.to_string());
        self.args.push(v.into());
        self
    }
    /// `col IN (?, ?, …)`, or nothing at all when no value was named, which is how "all of them"
    /// is spelt throughout: a filter naming nothing is not a filter.
    pub fn add_in(&mut self, col: &str, vals: &[String]) -> &mut Self {
        if vals.is_empty() {
            return self;
        }
        let holes = std::iter::repeat_n("?", vals.len()).collect::<Vec<_>>().join(", ");
        self.clauses.push(format!("{col} IN ({holes})"));
        for v in vals {
            self.args.push(v.clone().into());
        }
        self
    }
    pub fn raw(&mut self, clause: &str) -> &mut Self {
        self.clauses.push(clause.to_string());
        self
    }
    pub fn with(&self, clause: &str, v: impl Into<SqlValue>) -> Self {
        let mut c = self.clone();
        c.add(clause, v);
        c
    }
    pub fn with_raw(&self, clause: &str) -> Self {
        let mut c = self.clone();
        c.raw(clause);
        c
    }
    pub fn sql(&self) -> String {
        if self.clauses.is_empty() { String::new() } else { format!("WHERE {}", self.clauses.join(" AND ")) }
    }
}

/// The resolved filter for one request.
#[derive(Clone)]
pub struct Scope {
    pub days: i64,
    /// The days asked for by name, which win over `days`; `resolve` makes the window of them.
    pub span: Option<Span>,
    /// Start of the window (local midnight `days-1` days ago, or of a span's first day); `None` = from the beginning.
    pub since: Option<i64>,
    /// End of the window: the local midnight a span's last day ends at. `None` = now. Whatever reads `since` by itself
    /// reads this too.
    pub until: Option<i64>,
    /// Start of the window of as many days right before that one, a local midnight too: not `days` times 86,400 seconds
    /// earlier, which is an hour off when the clocks changed in between.
    pub before: Option<i64>,
    /// Whose plays are counted. Empty = everybody's. Never widened past what the caller may see.
    pub user_ids: Vec<String>,
    pub library_id: Option<String>,
    pub min_play_s: i64,
    /// What the caller may see; decides which fields survive and whose plays are counted.
    pub perms: crate::auth::Perms,
    /// What of the library the caller may see (`access.rs`): their libraries and titles, never whose plays are counted.
    /// Nothing until `resolve` has read it.
    pub access: crate::access::Access,
    /// Whose access `resolve` reads (the caller, and whether they administer Jellyfin); `None` once it has.
    pub viewer: Option<(String, bool)>,
}

/// A filter that may name several values at once: `type=Movie,Episode`. Naming nothing is not a
/// filter, which is how "all of them" is spelt. Capped, so that no caller can make the SQL
/// arbitrarily long, and de-duplicated, so that repeating a value cannot pad it either.
pub(crate) fn many(v: Option<&str>) -> Vec<String> {
    const MOST: usize = 50;
    let mut out: Vec<String> = vec![];
    for part in v.unwrap_or_default().split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !out.iter().any(|x| x == part) {
            out.push(part.to_string());
        }
        if out.len() == MOST {
            break;
        }
    }
    out
}

/// Whose rows a request may be about: the one place this rule is written down. Empty means
/// everybody. With "see everyone", the people the URL names; without it, always exactly the caller,
/// whoever the URL names and however many: the filter can narrow what somebody sees and never widen it.
pub fn pinned_users(user: &AuthUser, asked: &[String]) -> Vec<String> {
    if !user.perms.see_everyone {
        return vec![user.id.clone()];
    }
    let mut out: Vec<String> = vec![];
    for id in asked.iter().map(|s| crate::ids::asked(s)).filter(|s| !s.is_empty()) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// The same rule where exactly one person is the subject (their requests, their places). `None`
/// means everybody. Several named, and the first is taken, since those endpoints are about one person.
pub fn pinned_user(user: &AuthUser, asked: Option<&str>) -> Option<String> {
    pinned_users(user, &many(asked)).into_iter().next()
}

impl Scope {
    pub fn new(app: &App, user: &AuthUser, q: &FilterQuery) -> Self {
        let clean = |s: &Option<String>| s.as_deref().map(crate::ids::asked).filter(|s| !s.is_empty());
        Scope {
            days: q.days.unwrap_or(0).clamp(0, MOST_DAYS),
            span: Span::asked(q.from, q.to),
            since: None,
            until: None,
            before: None,
            // Without "see everyone" a request is pinned to the caller, whatever the URL asks for.
            user_ids: pinned_users(user, &many(q.user_id.as_deref())),
            library_id: clean(&q.library_id),
            min_play_s: app.settings().min_play_s,
            perms: user.perms,
            access: crate::access::Access::nothing(),
            viewer: Some((user.id.clone(), user.is_admin)),
        }
    }

    /// "Last 7 days" means today plus the six full local days before it, so the chart's
    /// buckets and the totals always describe exactly the same plays.
    pub fn resolve(mut self, conn: &Connection) -> Result<Self> {
        if let Some((id, is_admin)) = self.viewer.take() {
            self.access = crate::access::Access::of(conn, &id, is_admin)?;
        }
        if let Some(span) = self.span {
            let midnight = |day: Date| -> Result<i64> { Ok(conn.query_row("SELECT CAST(strftime('%s', ?1, 'utc') AS INTEGER)", [day.to_string()], |r| r.get(0))?) };
            let today: String = conn.query_row("SELECT date('now', 'localtime')", [], |r| r.get(0))?;
            let (first, last) = span.held(dates::day(&today).context("today")?);
            self.days = first.map_or(0, |f| dates::days_between(f, last) + 1);
            self.since = first.map(midnight).transpose()?;
            self.before = first.map(|f| midnight(f - self.days.days())).transpose()?;
            self.until = Some(midnight(last + 1.days())?);
        } else if self.days > 0 {
            let midnight = |days_ago: i64| -> Result<i64> {
                Ok(conn.query_row("SELECT CAST(strftime('%s', date('now', 'localtime', ?1), 'utc') AS INTEGER)", [format!("-{days_ago} days")], |r| r.get(0))?)
            };
            let since = midnight(self.days - 1)?;
            (self.since, self.before) = (Some(since), Some(midnight(2 * self.days - 1)?));
        }
        Ok(self)
    }

    /// What every view of this scope filters by, whatever its window: whose rows ([`Scope::whose`]), the library, and the
    /// minimum play length unless plays of any length are asked for. A new filter is added here, and reaches them all.
    fn base_with(&self, min_len: bool) -> Cond {
        let mut c = self.whose();
        if let Some(l) = &self.library_id {
            c.add("p.library_id = ?", l.clone());
        }
        if min_len && self.min_play_s > 0 {
            c.add("p.duration_s >= ?", self.min_play_s);
        }
        c
    }

    /// The window on top of [`Scope::base_with`]: from its start on, and to its end where it has one.
    fn cond_with(&self, min_len: bool) -> Cond {
        let mut c = self.base_with(min_len);
        if let Some(s) = self.since {
            c.add("p.started_at >= ?", s);
        }
        if let Some(u) = self.until {
            c.add("p.started_at < ?", u);
        }
        c
    }

    /// The same rows over all time, whatever window was asked for.
    fn all_time(&self) -> Scope {
        Scope { days: 0, span: None, since: None, until: None, before: None, ..self.clone() }
    }

    /// Whose rows the caller may see at all: the permission pin on its own, with no window and no
    /// other filter. For questions about a history rather than about one view of it.
    pub fn whose(&self) -> Cond {
        let mut c = Cond::default();
        c.add_in("p.user_id", &self.user_ids);
        c
    }

    pub fn cond(&self) -> Cond {
        self.cond_with(true)
    }

    /// The same window and pin, but plays of any length: for the one question where the minimum play
    /// length would hide the answer: a file nobody ever gets thirty seconds into.
    pub fn cond_any_length(&self) -> Cond {
        self.cond_with(false)
    }

    /// The window of equal length right before the current one.
    pub(crate) fn previous_cond(&self) -> Option<Cond> {
        let (since, before) = (self.since?, self.before?);
        let mut c = self.base_with(true);
        c.add("p.started_at >= ?", before);
        c.add("p.started_at < ?", since);
        Some(c)
    }
}

/// The local day the history begins on, everybody's or one person's; `None` while there is none. By the first play that
/// ended, which the index finds without reading the rest.
pub(crate) fn first_day(conn: &Connection, whose: Option<&str>) -> Result<Option<String>> {
    let (cond, args) = whose.map_or(("", vec![]), |u| ("WHERE user_id = ?", vec![u]));
    let sql = format!("SELECT date(started_at, 'unixepoch', 'localtime') FROM visible_playbacks {cond} ORDER BY ended_at LIMIT 1");
    Ok(conn.query_row(&sql, params_from_iter(args), |r| r.get(0)).optional()?)
}

async fn scoped<T, F>(app: &App, user: &AuthUser, q: &FilterQuery, f: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce(&Connection, &Scope) -> Result<T> + Send + 'static,
{
    let scope = Scope::new(app, user, q);
    Ok(app
        .db
        .call(move |c| {
            let scope = scope.resolve(c)?;
            f(c, &scope)
        })
        .await?)
}

// ---------------------------------------------------------------- building blocks

pub(crate) fn totals(conn: &Connection, cond: &Cond) -> Result<Value> {
    let sql = format!(
        "SELECT COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s,
                COUNT(DISTINCT p.user_id) AS active_users, COUNT(DISTINCT p.item_id) AS distinct_items
         FROM visible_playbacks p {}",
        cond.sql()
    );
    Ok(Value::Object(one_json(conn, &sql, &cond.args)?.unwrap_or_default()))
}

/// How many plays were of a film, of an episode and of a track: `movies`, `episodes` and `tracks`, beside [`totals`] on
/// a person's page and their public profile.
pub(crate) fn kinds(conn: &Connection, cond: &Cond) -> Result<Map<String, Value>> {
    let sql = format!(
        "SELECT COALESCE(SUM(p.item_type = 'Movie'), 0) AS movies, COALESCE(SUM(p.item_type = 'Episode'), 0) AS episodes,
                COALESCE(SUM(p.item_type = 'Audio'), 0) AS tracks FROM visible_playbacks p {}",
        cond.sql()
    );
    Ok(one_json(conn, &sql, &cond.args)?.unwrap_or_default())
}

/// Who played what `cond` holds (a title's plays, the plays of a person's titles), the fifty who watched longest: each
/// with their plays, their time and when they last did.
fn watchers(conn: &Connection, cond: &Cond) -> Result<Vec<Map<String, Value>>> {
    let sql = format!(
        "SELECT p.user_id, COALESCE(u.name, MAX(p.user_name)) AS user_name, (u.image_tag IS NOT NULL) AS has_image, COUNT(*) AS plays,
                COALESCE(SUM(p.duration_s), 0) AS watch_s, MAX(p.ended_at) AS last_played_at
         FROM visible_playbacks p LEFT JOIN users u ON u.id = p.user_id {} GROUP BY p.user_id ORDER BY watch_s DESC LIMIT 50",
        cond.sql()
    );
    rows_json(conn, &sql, &cond.args)
}

/// The three kinds FinStats charts by name; anything else is "Other". Every chart by kind of media, the Activity filter
/// and the SQL that says which a play is read this one list.
const CHARTED_TYPES: [&str; 3] = ["Movie", "Episode", "Audio"];
/// What the kinds not charted by name are called, together.
const OTHER_TYPES: &str = "Other";
/// The parts of a chart by kind of media, in the order it draws them: the charted kinds, then the rest.
pub(crate) const TYPE_GROUPS: [&str; 4] = [CHARTED_TYPES[0], CHARTED_TYPES[1], CHARTED_TYPES[2], OTHER_TYPES];

/// The charted kinds as SQL: `'Movie', 'Episode', 'Audio'`.
fn charted_types_sql() -> String {
    CHARTED_TYPES.map(|t| format!("'{t}'")).join(", ")
}

/// Which of `TYPE_GROUPS` a play is, as SQL over `visible_playbacks p`.
fn type_group_sql() -> String {
    format!("CASE WHEN p.item_type IN ({}) THEN p.item_type ELSE '{OTHER_TYPES}' END", charted_types_sql())
}

/// What one row or bucket holds of each part it is split into: (plays, watch_s).
type Parts = std::collections::HashMap<String, (i64, i64)>;

/// What one step of a series is: a local day, a week (called by its Monday) or a calendar month (`YYYY-MM`). Each one's
/// rule is written here only: the SQL that says which a moment falls in, where a series begins, and the step to the next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Bucket {
    Day,
    Week,
    Month,
}

impl Bucket {
    /// As the answers say it (`bucket`).
    pub(crate) fn name(self) -> &'static str {
        match self {
            Bucket::Day => "day",
            Bucket::Week => "week",
            Bucket::Month => "month",
        }
    }

    /// Which bucket `moment` (unix seconds, as SQL) falls in by local time, as SQL.
    fn of_sql(self, moment: &str) -> String {
        match self {
            Bucket::Day => format!("date({moment}, 'unixepoch', 'localtime')"),
            // The Monday of its week: on to the Sunday (a Sunday stays where it is), then six days back.
            Bucket::Week => format!("date({moment}, 'unixepoch', 'localtime', 'weekday 0', '-6 days')"),
            Bucket::Month => format!("strftime('%Y-%m', {moment}, 'unixepoch', 'localtime')"),
        }
    }

    /// The bucket a play began in, over `visible_playbacks p`.
    fn column_sql(self) -> String {
        self.of_sql("p.started_at")
    }

    /// A statement that says the bucket of one moment, `?1`.
    fn moment_sql(self) -> String {
        format!("SELECT {}", self.of_sql("?1"))
    }

    /// The first day of the bucket a day is in: where a series begins.
    fn first_day(self, day: dates::Date) -> dates::Date {
        match self {
            Bucket::Day => day,
            Bucket::Week => dates::monday(day),
            Bucket::Month => day.first_of_month(),
        }
    }

    /// From one bucket's first day to the next one's.
    fn step(self) -> jiff::Span {
        match self {
            Bucket::Day => 1.day(),
            Bucket::Week => 7.days(),
            Bucket::Month => 1.month(),
        }
    }

    /// What the bucket beginning on `first` is called, as `of_sql` calls it.
    fn key(self, first: dates::Date) -> String {
        if self == Bucket::Month { dates::month_key(first) } else { first.to_string() }
    }
}

impl serde::Serialize for Bucket {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// Gap-free time series. Day buckets, or ISO weeks once the span passes 120 days.
pub(crate) fn daily(conn: &Connection, scope: &Scope, cond: &Cond) -> Result<(Vec<Value>, Bucket)> {
    let (rows, bucket) = periods(conn, scope, cond, SplitBy::Type, false)?;
    let rows = rows
        .into_iter()
        .map(|mut r| {
            if let Some(o) = r.as_object_mut()
                && let Some(by) = o.remove("by")
            {
                o.insert("by_type".into(), by);
            }
            r
        })
        .collect();
    Ok((rows, bucket))
}

/// A gap-free series of `{date, plays, watch_s, by}`, each part of `by` as `[plays, watch_s]`. Day buckets, or ISO weeks
/// once the span passes 120 days; or calendar months (`date` is then `YYYY-MM`) from the first month to the last.
fn periods(conn: &Connection, scope: &Scope, cond: &Cond, by: SplitBy, monthly: bool) -> Result<(Vec<Value>, Bucket)> {
    // The last day of a span, else today.
    let last: String = match scope.until {
        Some(u) => conn.query_row("SELECT date(?1, 'unixepoch', 'localtime')", [u - 1], |r| r.get(0))?,
        None => conn.query_row("SELECT date('now', 'localtime')", [], |r| r.get(0))?,
    };
    let last = dates::day(&last).context("the last day")?;
    let first: Option<String> = match scope.since {
        Some(s) => conn.query_row("SELECT date(?1, 'unixepoch', 'localtime')", [s], |r| r.get(0))?,
        None => conn.query_row(
            &format!("SELECT date(MIN(p.started_at), 'unixepoch', 'localtime') FROM visible_playbacks p {}", cond.sql()),
            params_from_iter(cond.args.iter()),
            |r| r.get(0),
        )?,
    };
    let Some(first) = first.and_then(|f| dates::day(&f)) else {
        return Ok((vec![], if monthly { Bucket::Month } else { Bucket::Day }));
    };
    let bucket = if monthly {
        Bucket::Month
    } else if dates::days_between(first, last) > 120 {
        Bucket::Week
    } else {
        Bucket::Day
    };
    let sql = format!("SELECT {} AS d, {} AS g, COUNT(*), COALESCE(SUM(p.duration_s), 0) FROM visible_playbacks p {} GROUP BY d, g", bucket.column_sql(), by.sql(), cond.sql());
    // date → (its total, its parts). A play whose part is unknown counts in the total only.
    let mut found: std::collections::HashMap<String, ((i64, i64), Parts)> = Default::default();
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(cond.args.iter()))?;
    while let Some(r) = rows.next()? {
        let (date, part, n, w): (String, Option<String>, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
        let (total, parts) = found.entry(date).or_default();
        *total = (total.0 + n, total.1 + w);
        if let Some(part) = part {
            let e = parts.entry(part).or_default();
            *e = (e.0 + n, e.1 + w);
        }
    }

    let mut cursor = bucket.first_day(first);
    let mut out = vec![];
    while cursor <= last {
        let date = bucket.key(cursor);
        let ((plays, watch), parts) = found.remove(&date).unwrap_or_default();
        out.push(json!({ "date": date, "plays": plays, "watch_s": watch, "by": by.parts(&parts) }));
        cursor = cursor.saturating_add(bucket.step());
    }
    Ok((out, bucket))
}

pub(crate) fn heatmap(conn: &Connection, cond: &Cond) -> Result<Value> {
    let sql = format!(
        "SELECT CAST(strftime('%w', p.started_at, 'unixepoch', 'localtime') AS INTEGER),
                CAST(strftime('%H', p.started_at, 'unixepoch', 'localtime') AS INTEGER),
                {},
                COUNT(*), COALESCE(SUM(p.duration_s), 0)
         FROM visible_playbacks p {} GROUP BY 1, 2, 3",
        type_group_sql(),
        cond.sql()
    );
    let mut plays = vec![vec![0i64; 24]; 7];
    let mut watch = vec![vec![0i64; 24]; 7];
    // Per kind of media, [plays, watch_s] by weekday (0 = Monday) and by hour: what the Graphs page stacks.
    let mut by_type: Map<String, Value> = Map::new();
    type ByDayAndHour = (Vec<[i64; 2]>, Vec<[i64; 2]>);
    let mut kinds: std::collections::HashMap<String, ByDayAndHour> = TYPE_GROUPS.into_iter().map(|k| (k.to_string(), (vec![[0; 2]; 7], vec![[0; 2]; 24]))).collect();
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(cond.args.iter()))?;
    while let Some(r) = rows.next()? {
        let (dow, hour, kind, n, w): (i64, i64, String, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
        let (day, hour) = (((dow + 6) % 7) as usize, hour.clamp(0, 23) as usize); // SQLite: 0 = Sunday. Ours: 0 = Monday.
        plays[day][hour] += n;
        watch[day][hour] += w;
        if let Some((days, hours)) = kinds.get_mut(&kind) {
            days[day] = [days[day][0] + n, days[day][1] + w];
            hours[hour] = [hours[hour][0] + n, hours[hour][1] + w];
        }
    }
    for (kind, (days, hours)) in kinds {
        by_type.insert(kind, json!({ "weekday": days, "hour": hours }));
    }
    Ok(json!({ "plays": plays, "watch_s": watch, "by_type": by_type }))
}

/// `expr` is grouped on; rows beyond `max` are folded into "Other".
fn buckets(conn: &Connection, cond: &Cond, expr: &str, from_extra: &str, max: usize) -> Result<Vec<Value>> {
    let sql = format!(
        "SELECT {expr} AS name, COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s
         FROM visible_playbacks p {from_extra} {} GROUP BY 1 HAVING name IS NOT NULL ORDER BY plays DESC, watch_s DESC",
        cond.sql()
    );
    Ok(top_and_other(rows_json(conn, &sql, &cond.args)?, max))
}

/// The first `max` buckets as they are, and the rest summed into one called "Other".
fn top_and_other(rows: Vec<Map<String, Value>>, max: usize) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    let (mut other_p, mut other_w) = (0i64, 0i64);
    for (i, r) in rows.into_iter().enumerate() {
        if i < max {
            out.push(Value::Object(r));
        } else {
            other_p += r["plays"].as_i64().unwrap_or(0);
            other_w += r["watch_s"].as_i64().unwrap_or(0);
        }
    }
    if other_p > 0 {
        out.push(json!({ "name": "Other", "plays": other_p, "watch_s": other_w }));
    }
    out
}

const RESOLUTION_SQL: &str = "CASE
    WHEN p.width IS NULL AND p.height IS NULL THEN NULL
    WHEN p.width >= 3800 OR p.height >= 2000 THEN '4K'
    WHEN p.width >= 2500 OR p.height >= 1400 THEN '1440p'
    WHEN p.width >= 1900 OR p.height >= 1000 THEN '1080p'
    WHEN p.width >= 1260 OR p.height >= 700 THEN '720p'
    WHEN p.width >= 1000 OR p.height >= 560 THEN '576p'
    WHEN p.width >= 700 OR p.height >= 400 THEN '480p'
    ELSE 'SD' END";

const CHANNELS_SQL: &str = "CASE p.audio_channels WHEN 0 THEN NULL WHEN 1 THEN 'Mono' WHEN 2 THEN 'Stereo'
    WHEN 6 THEN '5.1' WHEN 8 THEN '7.1' ELSE p.audio_channels || ' ch' END";

/// The words a top list's `sort` may be, as `Rank::asked` reads them, for whatever offers them to a client.
pub(crate) const TOP_SORTS: [&str; 3] = ["watch", "plays", "users"];

/// What a top list is ranked by: time watched (the default), plays, or how many different people played it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Rank {
    Watch,
    Plays,
    Viewers,
}

impl Rank {
    /// The `sort` a top list was asked for; anything else is the default.
    fn asked(sort: Option<&str>) -> Rank {
        match sort {
            Some("plays") => Rank::Plays,
            Some("users") => Rank::Viewers,
            _ => Rank::Watch,
        }
    }
}

pub(crate) fn top(conn: &Connection, cond: &Cond, kind: &str, limit: i64, rank: Rank) -> Result<Vec<Value>> {
    let order = match rank {
        Rank::Plays => "plays DESC, watch_s DESC",
        // People are what is counted; a list of people has none of its own to count.
        Rank::Viewers if kind != "users" => "users DESC, plays DESC, name COLLATE NOCASE",
        _ => "watch_s DESC, plays DESC",
    };
    let agg = "COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s, COUNT(DISTINCT p.user_id) AS users, MAX(p.ended_at) AS last_played";
    // Whether the title has a poster and a backdrop, so a page asks for neither when it is not there.
    // …and whether the library still has it, as a play says (`item_exists`), so a page links only to what is there.
    let pictures = "(i.image_tag IS NOT NULL) AS has_image, (i.backdrop_tag IS NOT NULL) AS has_backdrop, (i.id IS NOT NULL AND i.removed = 0) AS item_exists";
    let (sql, cond) = match kind {
        "movies" | "music" => {
            let ty = if kind == "movies" { "Movie" } else { "Audio" };
            let sub = if kind == "movies" { "CAST(i.production_year AS TEXT)" } else { "COALESCE(i.album_artist, i.album)" };
            let c = cond.with("p.item_type = ?", ty.to_string());
            (
                format!(
                    "SELECT p.item_id AS id, COALESCE(i.name, MAX(p.item_name)) AS name, {sub} AS sub, p.item_id AS image_item_id, {agg}, {pictures}
                     FROM visible_playbacks p LEFT JOIN items i ON i.id = p.item_id {} GROUP BY p.item_id ORDER BY {order} LIMIT {limit}",
                    c.sql()
                ),
                c,
            )
        }
        "series" => {
            let c = cond.with_raw("p.item_type = 'Episode'");
            (
                format!(
                    "SELECT p.series_id AS id, COALESCE(i.name, MAX(p.series_name), 'Unknown series') AS name,
                            CAST(i.production_year AS TEXT) AS sub, p.series_id AS image_item_id, {agg}, {pictures}
                     FROM visible_playbacks p LEFT JOIN items i ON i.id = p.series_id {}
                     GROUP BY COALESCE(p.series_id, p.series_name) ORDER BY {order} LIMIT {limit}",
                    c.sql()
                ),
                c,
            )
        }
        "users" => (
            format!(
                "SELECT p.user_id AS id, COALESCE(u.name, MAX(p.user_name)) AS name, NULL AS sub, NULL AS image_item_id, (u.image_tag IS NOT NULL) AS has_image,
                        COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s, MAX(p.ended_at) AS last_played
                 FROM visible_playbacks p LEFT JOIN users u ON u.id = p.user_id {} GROUP BY p.user_id ORDER BY {order} LIMIT {limit}",
                cond.sql()
            ),
            cond.clone(),
        ),
        "clients" | "devices" => {
            let col = if kind == "clients" { "p.client" } else { "p.device_name" };
            let c = cond.with_raw(&format!("{col} IS NOT NULL"));
            (
                format!(
                    "SELECT NULL AS id, {col} AS name, NULL AS sub, NULL AS image_item_id, {agg}
                     FROM visible_playbacks p {} GROUP BY {col} ORDER BY {order} LIMIT {limit}",
                    c.sql()
                ),
                c,
            )
        }
        "libraries" => {
            let c = cond.with_raw("p.library_id IS NOT NULL");
            (
                format!(
                    "SELECT p.library_id AS id, COALESCE(l.name, 'Removed library') AS name, l.collection_type AS sub, p.library_id AS image_item_id, {agg}
                     FROM visible_playbacks p LEFT JOIN libraries l ON l.id = p.library_id {} GROUP BY p.library_id ORDER BY {order} LIMIT {limit}",
                    c.sql()
                ),
                c,
            )
        }
        // Whatever the library holds: series for shows, the item itself for everything else.
        "library_items" => (
            format!(
                "SELECT COALESCE(p.series_id, p.item_id) AS id,
                        COALESCE(i.name, MAX(COALESCE(p.series_name, p.item_name))) AS name,
                        COALESCE(CAST(i.production_year AS TEXT), i.album_artist) AS sub,
                        COALESCE(p.series_id, p.item_id) AS image_item_id, {agg}
                 FROM visible_playbacks p LEFT JOIN items i ON i.id = COALESCE(p.series_id, p.item_id) {}
                 GROUP BY COALESCE(p.series_id, p.item_id) ORDER BY {order} LIMIT {limit}",
                cond.sql()
            ),
            cond.clone(),
        ),
        _ => anyhow::bail!("unknown kind"),
    };
    Ok(rows_json(conn, &sql, &cond.args)?.into_iter().map(Value::Object).collect())
}

// ---------------------------------------------------------------- plays

const PLAY_SELECT: &str = "SELECT p.id, p.source, p.active, p.user_id, COALESCE(u.name, p.user_name) AS user_name,
    p.item_id, p.item_name, p.item_type, p.series_id, p.series_name, p.season_number, p.episode_number,
    CASE WHEN p.item_type = 'Episode' AND p.series_id IS NOT NULL THEN p.series_id ELSE p.item_id END AS image_item_id,
    (i.id IS NOT NULL AND i.removed = 0) AS item_exists,
    p.started_at, p.ended_at, p.duration_s, p.paused_s, p.position_s,
    COALESCE(p.runtime_s, i.runtime_s) AS runtime_s,
    p.client, p.device_name, p.device_id, p.app_version, p.remote_ip, p.play_method, p.container, p.bitrate,
    p.video_codec, p.width, p.height, p.video_range, p.bit_depth,
    p.audio_codec, p.audio_channels, p.audio_language, p.subtitle_codec, p.subtitle_language, p.transcode,
    p.pause_count, p.seek_count, p.start_position_s, p.is_local, p.group_id, p.deleted_at,
    CASE WHEN p.group_id IS NULL THEN NULL ELSE (SELECT COUNT(DISTINCT g.user_id) FROM visible_playbacks g WHERE g.group_id = p.group_id) END AS group_size
  FROM visible_playbacks p
  LEFT JOIN items i ON i.id = p.item_id
  LEFT JOIN users u ON u.id = p.user_id";

/// How `PLAY_SELECT` counts a group, and how it counts one for whoever may see only themselves: the people whose play
/// ran alongside this one (`MET_SQL`). A group is joined through anybody in it, so its whole size told them of people
/// their play never met.
const GROUP_SIZE_ALL: &str = "WHERE g.group_id = p.group_id) END AS group_size";
const GROUP_SIZE_MET: &str = "WHERE g.group_id = p.group_id AND (g.user_id = p.user_id OR MIN(g.ended_at, p.ended_at) - MAX(g.started_at, p.started_at) >= 120)) END AS group_size";
/// Of a play `m` and another `p`, that they ran alongside each other for the two minutes grouping asks
/// (`groups::MIN_OVERLAP_S`).
const MET_SQL: &str = "AND MIN(m.ended_at, p.ended_at) - MAX(m.started_at, p.started_at) >= 120";

/// `PLAY_SELECT`, its group counted as the caller may be told it.
fn play_select(see_everyone: bool) -> String {
    if see_everyone { PLAY_SELECT.to_string() } else { PLAY_SELECT.replacen(GROUP_SIZE_ALL, GROUP_SIZE_MET, 1) }
}

/// `PLAY_SELECT` for a page of plays from `from`, without the transcode: only one play's detail shows it
/// (`decorate_play`), and a page read and parsed it for every play only to leave it out.
fn list_select(see_everyone: bool, from: &str) -> String {
    play_select(see_everyone).replacen(" p.transcode,", "", 1).replacen("FROM visible_playbacks p\n", &format!("FROM {from} p\n"), 1)
}

const DETAIL_ONLY: [&str; 12] = [
    "device_id", "bitrate", "video_codec", "width", "height", "video_range", "bit_depth", "audio_codec", "audio_channels",
    "audio_language", "subtitle_codec", "subtitle_language",
];

/// A text column of a row read by `row_json`, if it holds one.
pub(crate) fn text(m: &Map<String, Value>, k: &str) -> Option<String> {
    m.get(k).and_then(Value::as_str).map(str::to_string)
}

/// A whole-number column of a row read by `row_json`, if it holds one.
pub(crate) fn num(m: &Map<String, Value>, k: &str) -> Option<i64> {
    m.get(k).and_then(Value::as_i64)
}

fn decorate_play(mut m: Map<String, Value>, see_network: bool, detail: bool) -> Value {
    let video = media::video_label(text(&m, "video_codec").as_deref(), num(&m, "width"), num(&m, "height"), text(&m, "video_range").as_deref());
    let audio = media::audio_label(text(&m, "audio_codec").as_deref(), num(&m, "audio_channels"), text(&m, "audio_language").as_deref());
    let subtitle = media::subtitle_label(if detail { text(&m, "subtitle_codec") } else { None }.as_deref(), text(&m, "subtitle_language").as_deref());

    // `playback::STOP_S`, in Rust: where it stopped for a play that knows, otherwise how long it ran.
    let completion = match (num(&m, "runtime_s").filter(|r| *r > 0), num(&m, "position_s"), num(&m, "duration_s")) {
        (Some(rt), Some(pos), _) => Some((pos as f64 / rt as f64).clamp(0.0, 1.0)),
        (Some(rt), None, Some(d)) => Some((d as f64 / rt as f64).clamp(0.0, 1.0)),
        _ => None,
    };
    m.insert("video".into(), json!(video));
    m.insert("audio".into(), json!(audio));
    m.insert("subtitle".into(), json!(subtitle));
    m.insert("completion".into(), json!(completion.map(|c| (c * 1000.0).round() / 1000.0)));

    if !see_network {
        m.insert("remote_ip".into(), Value::Null);
        m.insert("device_id".into(), Value::Null);
        m.insert("is_local".into(), Value::Null);
    }
    if !detail {
        m.remove("start_position_s");
        for k in DETAIL_ONLY {
            m.remove(k);
        }
        m.remove("transcode");
    }
    Value::Object(m)
}

#[derive(Deserialize, Default)]
pub struct ActivityQuery {
    // Not `#[serde(flatten)]`: flattening makes serde_urlencoded hand numbers over as strings.
    days: Option<i64>,
    from: Option<Day>,
    to: Option<Day>,
    user_id: Option<String>,
    library_id: Option<String>,
    page: Option<i64>,
    per_page: Option<i64>,
    q: Option<String>,
    method: Option<String>,
    #[serde(rename = "type")]
    item_type: Option<String>,
    item_id: Option<String>,
    series_id: Option<String>,
    source: Option<String>,
    sort: Option<String>,
    dir: Option<String>,
    /// `1`: the plays in the trash instead of history, scoped the same way.
    deleted: Option<i64>,
    /// `1`: only plays that went far enough to count as seen (`playback::SEEN_AT`, the profile's rule).
    watched: Option<i64>,
}

/// The words of a `q` filter, each one ready for LIKE: cut to a length a word can plausibly be, then
/// escaped. The cut is part of building the pattern rather than a check somewhere above it, because
/// SQLite refuses a LIKE pattern longer than `SQLITE_MAX_LIKE_PATTERN_LENGTH` (50 000) with an error,
/// so `?q=<50 000 letters>` was a 500 and a line in the log, from any signed-in caller. Escaping comes
/// after the cut: the other way round, a trim could leave half of an escape pair behind.
pub(crate) fn like_words(q: Option<&str>) -> Vec<String> {
    const WORDS: usize = 8;
    const LONGEST: usize = 100;
    q.unwrap_or_default()
        .split_whitespace()
        .take(WORDS)
        .map(|w| {
            let w: String = w.chars().take(LONGEST).collect();
            format!("%{}%", w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
        })
        .collect()
}

/// The words a sorted list's `dir` may be, as `order_by` reads them, for whatever offers them to a client.
pub(crate) const DIRS: [&str; 2] = ["asc", "desc"];

/// `ORDER BY` for a paginated list: a whitelisted column, empty values last whichever way it runs,
/// and a fixed tiebreaker so pages never shuffle. Unknown keys fall back to the default order.
pub(crate) fn order_by(columns: &[(&str, &str)], sort: Option<&str>, dir: Option<&str>, default: &str) -> String {
    let Some((_, expr)) = sort.and_then(|k| columns.iter().find(|(key, _)| *key == k)) else { return default.to_string() };
    let dir = if dir == Some("asc") { "ASC" } else { "DESC" };
    format!("({expr}) IS NULL, {expr} {dir}, {default}")
}

/// The trackers a play can have come from: the live collector, or an import from one of the other
/// trackers, each named by its own producer, so a new importer cannot be left out of the filter.
/// In the order the Activity filter offers them.
pub(crate) const SOURCES: [&str; 4] = [crate::collector::SOURCE, crate::import::SOURCE, crate::streamystats::SOURCE, crate::tautulli::SOURCE];

/// The `source` filter, chosen from [`SOURCES`] rather than passed through, because the value reaches SQL.
/// Anything else, an empty value included, means all of them, which is what the filter shows when
/// nobody has picked one.
pub(crate) fn source_filter(asked: Option<&str>) -> Option<&'static str> {
    let asked = asked?;
    SOURCES.into_iter().find(|s| *s == asked)
}

/// Which trackers this history came from, in [`SOURCES`] order so the filter never reshuffles.
///
/// `whose` is the caller's permission scope and nothing else: no window, no library, no search. It
/// answers what somebody's history is *made of* rather than what the view in front of them happens
/// to contain, so the filter does not appear and disappear as they change the days. The scope still
/// applies: a person who may only see their own plays must not learn that somebody else's history
/// was imported from somewhere.
pub(crate) fn sources_present(conn: &Connection, whose: &Cond) -> Result<Vec<&'static str>> {
    let mut out = vec![];
    for source in SOURCES {
        let cond = whose.with("p.source = ?", source.to_string());
        let sql = format!("SELECT EXISTS(SELECT 1 FROM visible_playbacks p {})", cond.sql());
        if conn.query_row(&sql, params_from_iter(cond.args.iter()), |r| r.get::<_, bool>(0))? {
            out.push(source);
        }
    }
    Ok(out)
}

/// The media-type filter as a clause and the values to bind, or `None` when it asks for everything
/// (nothing named, or all four), both of which are "no filter".
///
/// "Other" is not a type but the absence of the three named ones, so it cannot join them in an `IN`
/// list: asking for films *and* other has to mean either.
fn type_clause(types: &[String]) -> Option<(String, Vec<String>)> {
    if types.is_empty() {
        return None;
    }
    let other = types.iter().any(|t| t == OTHER_TYPES);
    let named: Vec<String> = types.iter().filter(|t| CHARTED_TYPES.contains(&t.as_str())).cloned().collect();
    if other && named.len() == CHARTED_TYPES.len() {
        return None;
    }
    let mut ors: Vec<String> = vec![];
    if !named.is_empty() {
        let holes = std::iter::repeat_n("?", named.len()).collect::<Vec<_>>().join(", ");
        ors.push(format!("p.item_type IN ({holes})"));
    }
    if other {
        ors.push(format!("p.item_type NOT IN ({})", charted_types_sql()));
    }
    // Only names FinStats does not chart: an IN of exactly those, nothing clever.
    if ors.is_empty() {
        let holes = std::iter::repeat_n("?", types.len()).collect::<Vec<_>>().join(", ");
        return Some((format!("(p.item_type IN ({holes}))"), types.to_vec()));
    }
    Some((format!("({})", ors.join(" OR ")), named))
}

pub(crate) const ACTIVITY_SORTS: [(&str, &str); 8] = [
    ("when", "p.ended_at"),
    ("user", "COALESCE(u.name, p.user_name) COLLATE NOCASE"),
    ("title", "COALESCE(p.series_name, p.item_name) COLLATE NOCASE"),
    ("watched", "p.duration_s"),
    // The same rule as the `completion` field (`playback::PLAY_FRAC`).
    ("progress", PLAY_FRAC),
    ("client", "p.client COLLATE NOCASE"),
    ("method", "p.play_method"),
    ("ip", "p.remote_ip"),
];

pub async fn activity(State(app): State<App>, user: AuthUser, Query(q): Query<ActivityQuery>) -> ApiResult {
    let filter = FilterQuery { days: q.days, from: q.from, to: q.to, user_id: q.user_id.clone(), library_id: q.library_id.clone() };
    Ok(Json(scoped(&app, &user, &filter, move |c, scope| activity_page(c, scope, q)).await?))
}

/// How many plays a page of Activity has. Titles are joined only when a condition reads them (`watched` reads a title's
/// runtime): SQLite keeps a LEFT JOIN nobody reads, one lookup per counted play.
fn activity_count_sql(from: &str, cond: &str, reads_titles: bool) -> String {
    let titles = if reads_titles { "LEFT JOIN items i ON i.id = p.item_id" } else { "" };
    format!("SELECT COUNT(*) FROM {from} p {titles} {cond}")
}

/// One page of history (or of the trash) for `scope`, narrowed by the rest of `q`.
fn activity_page(c: &Connection, scope: &Scope, q: ActivityQuery) -> Result<Value> {
    let page = Page::of(q.page, q.per_page, 50, 200);
    let mut cond = scope.cond();
    cond.add_in("p.play_method", &many(q.method.as_deref()));
    if let Some((sql, vals)) = type_clause(&many(q.item_type.as_deref())) {
        cond.clauses.push(sql);
        for v in vals {
            cond.args.push(v.into());
        }
    }
    if let Some(id) = q.item_id.filter(|s| !s.is_empty()) {
        cond.add("p.item_id = ?", crate::ids::asked(&id));
    }
    if let Some(id) = q.series_id.filter(|s| !s.is_empty()) {
        cond.add("p.series_id = ?", crate::ids::asked(&id));
    }
    let sources: Vec<String> = many(q.source.as_deref()).iter().filter_map(|s| source_filter(Some(s))).map(str::to_string).collect();
    cond.add_in("p.source", &sources);
    if q.watched == Some(1) {
        cond.add(&format!("{PLAY_FRAC} >= ?"), SEEN_AT);
    }
    // Word by word: "alya opera" finds plays of Alya… on Opera. Every word must be somewhere in the row.
    for like in like_words(q.q.as_deref()) {
        let mut fields = vec!["p.item_name", "p.series_name", "p.user_name", "p.client", "p.device_name"];
        if scope.perms.see_network {
            fields.push("p.remote_ip");
        }
        let mut ors: Vec<String> = fields.iter().map(|f| format!("{f} LIKE ? ESCAPE '\\'")).collect();
        // The name on the row is the one they have now; `p.user_name` is the one they had when it was played.
        ors.push("p.user_id IN (SELECT id FROM users WHERE name LIKE ? ESCAPE '\\')".into());
        cond.clauses.push(format!("({})", ors.join(" OR ")));
        for _ in &ors {
            cond.args.push(like.clone().into());
        }
    }
    // The trash is listed like history, from its own view, newest deletion first.
    let trash = q.deleted == Some(1);
    let from = if trash { "trashed_playbacks" } else { "visible_playbacks" };
    let reads_titles = q.watched == Some(1);
    let total: i64 = c.query_row(&activity_count_sql(from, &cond.sql(), reads_titles), params_from_iter(cond.args.iter()), |r| r.get(0))?;
    // Sorting by address is only for those who are shown addresses.
    let sort = q.sort.as_deref().filter(|k| *k != "ip" || scope.perms.see_network);
    let order = order_by(&ACTIVITY_SORTS, sort, q.dir.as_deref(), if trash { "p.deleted_at DESC, p.id DESC" } else { "p.ended_at DESC, p.id DESC" });
    let select = list_select(scope.perms.see_everyone, from);
    let sql = format!("{select} {} ORDER BY {order} LIMIT {} OFFSET {}", cond.sql(), page.limit(), page.offset());
    let rows: Vec<Value> = rows_json(c, &sql, &cond.args)?
        .into_iter()
        .map(|mut m| {
            let purge_at = m.get("deleted_at").and_then(Value::as_i64).map(|at| at.saturating_add(crate::trash::KEEP_S));
            m.insert("purge_at".into(), json!(purge_at));
            decorate_play(m, scope.perms.see_network, false)
        })
        .collect();
    // What this history is made of, so the page can offer a filter for it, and leave it out
    // when there is only one answer.
    let sources = sources_present(c, &scope.whose())?;
    // How many of these filters' plays wait in the trash, for whoever may bring them back: the page offers the trash
    // only when it holds something.
    let in_trash: Option<i64> = if scope.perms.manage && !trash {
        Some(c.query_row(&activity_count_sql("trashed_playbacks", &cond.sql(), reads_titles), params_from_iter(cond.args.iter()), |r| r.get(0))?)
    } else {
        None
    };
    Ok(json!({ "total": total, "page": page.number(), "per_page": page.limit(), "rows": rows, "sources": sources, "in_trash": in_trash }))
}

pub async fn activity_detail(State(app): State<App>, user: AuthUser, Path(id): Path<i64>) -> ApiResult {
    let found = scoped(&app, &user, &FilterQuery::default(), move |c, scope| play_detail(c, scope, id)).await?;
    found.map(Json).ok_or_else(|| ApiError::not_found("Play"))
}

/// One play as `GET /api/activity/{id}` answers it, with its timeline and the people it was watched with.
fn play_detail(c: &Connection, scope: &Scope, id: i64) -> Result<Option<Value>> {
    let mut cond = Cond::default();
    cond.add("p.id = ?", id);
    cond.add_in("p.user_id", &scope.user_ids);
    let Some(play) = one_json(c, &format!("{} {}", play_select(scope.perms.see_everyone), cond.sql()), &cond.args)? else { return Ok(None) };
    let mut play = decorate_play(play, scope.perms.see_network, true);
    let events = rows_json(c, "SELECT at, kind, position_s, from_s, detail FROM playback_events WHERE playback_id = ?1 ORDER BY id", &[id.into()])?;
    play["events"] = json!(events);
    // The people it was watched with: everyone in its group, or, for whoever may see only themselves, those whose play
    // ran alongside this one (`MET_SQL`).
    let met = if scope.perms.see_everyone { "" } else { MET_SQL };
    let with = match play["group_id"].as_i64() {
        Some(g) => rows_json(
            c,
            &format!(
                "SELECT DISTINCT p.user_id, COALESCE(u.name, p.user_name) AS user_name FROM visible_playbacks p LEFT JOIN users u ON u.id = p.user_id
                 WHERE p.group_id = ?1 AND p.user_id <> ?2 AND EXISTS (SELECT 1 FROM visible_playbacks m WHERE m.id = ?3 {met}) ORDER BY 2"
            ),
            &[g.into(), play["user_id"].as_str().unwrap_or_default().to_string().into(), id.into()],
        )?,
        None => vec![],
    };
    play["watched_with"] = json!(with);
    Ok(Some(play))
}

#[derive(Deserialize)]
pub struct TrashBody {
    deleted: bool,
}

/// `PUT /api/activity/{id}` `{"deleted": true|false}`: a finished play into the trash, or back out of it. Audited only
/// when it moved; asking for the state a play is already in answers that state.
pub async fn activity_set_deleted(State(app): State<App>, Manager(user): Manager, Path(id): Path<i64>, Json(body): Json<TrashBody>) -> ApiResult {
    let actor = crate::audit::Actor::from(&user);
    let window = app.settings().group_window_s;
    // Whose plays may be moved is whose plays may be seen: without `see_everyone`, somebody else's is no play at all.
    let only = (!user.perms.see_everyone).then(|| user.id.clone());
    let state = app
        .db
        .call(move |c| {
            if let Some(me) = &only {
                let theirs: Option<String> = c.query_row("SELECT user_id FROM playbacks WHERE id = ?1", [id], |r| r.get(0)).optional()?;
                if theirs.as_ref() != Some(me) {
                    return Ok(None);
                }
            }
            let state = crate::trash::set_play_deleted(c, id, body.deleted, db::now(), window)?;
            if let Some(s) = state.as_ref().filter(|s| s.changed) {
                let kind = if body.deleted { "play_deleted" } else { "play_undeleted" };
                crate::audit::record_quietly(c, &crate::audit::Entry::new(kind, actor).target(id.to_string()).detail(json!({ "title": s.title, "user": s.user, "started_at": s.started_at })));
            }
            Ok(state)
        })
        .await?
        .ok_or_else(|| ApiError::not_found("Play"))?;
    Ok(Json(json!({ "ok": true, "id": id, "deleted": state.deleted_at.is_some(), "deleted_at": state.deleted_at, "purge_at": state.purge_at() })))
}

// ---------------------------------------------------------------- stats endpoints

fn overview_library(c: &Connection, scope: &Scope) -> Result<Option<Map<String, Value>>> {
    let mut lib = match &scope.library_id {
        Some(l) => Cond::default().with("library_id = ?", l.clone()),
        None => Cond::default(),
    }
    .with_raw("removed = 0");
    // Of what the caller may see (`access.rs`).
    let (seen, seen_args) = scope.access.items_sql("items");
    lib.raw(&seen);
    lib.args.extend(seen_args);
    one_json(
        c,
        &format!(
            "SELECT COALESCE(SUM(type = 'Movie'), 0) AS movies, COALESCE(SUM(type = 'Series'), 0) AS series,
                    COALESCE(SUM(type = 'Episode'), 0) AS episodes, COALESCE(SUM(type = 'Audio'), 0) AS tracks,
                    CAST(TOTAL(size_bytes) AS INTEGER) AS size_bytes,
                    (SELECT COUNT(*) FROM users WHERE removed = 0) AS users
             FROM items {}",
            lib.sql()
        ),
        &lib.args,
    )
}

pub async fn overview(State(app): State<App>, user: AuthUser, Query(q): Query<FilterQuery>) -> ApiResult {
    // The totals and the day-by-day series each read every play in the window, and need nothing from each other.
    let scope = resolved(&app, &user, &q).await?;
    let (totals, (series, bucket), (previous, library)) = tokio::try_join!(
        apart(app.clone(), scope.clone(), |c, s| totals(c, &s.cond())),
        apart(app.clone(), scope.clone(), |c, s| daily(c, s, &s.cond())),
        apart(app.clone(), scope.clone(), |c, s| Ok((s.previous_cond().map(|p| totals(c, &p)).transpose()?, overview_library(c, s)?))),
    )?;
    Ok(Json(json!({ "totals": totals, "previous": previous, "daily": series, "bucket": bucket, "library": library })))
}

#[derive(Deserialize)]
pub struct TopQuery {
    // Not `#[serde(flatten)]`: flattening makes serde_urlencoded hand numbers over as strings.
    days: Option<i64>,
    from: Option<Day>,
    to: Option<Day>,
    user_id: Option<String>,
    library_id: Option<String>,
    kind: Option<String>,
    limit: Option<i64>,
    sort: Option<String>,
}

/// What `/api/stats/top` ranks.
pub(crate) const TOP_KINDS: [&str; 7] = ["movies", "series", "music", "users", "clients", "devices", "libraries"];

pub async fn top_handler(State(app): State<App>, user: AuthUser, Query(q): Query<TopQuery>) -> ApiResult {
    let kind = q.kind.clone().unwrap_or_else(|| "movies".into());
    if !TOP_KINDS.contains(&kind.as_str()) {
        return Err(ApiError::bad_request(crate::i18n::t("server.stats.unknown_kind", &[])));
    }
    let limit = q.limit.unwrap_or(10).clamp(1, 100);
    let rank = Rank::asked(q.sort.as_deref());
    let filter = FilterQuery { days: q.days, from: q.from, to: q.to, user_id: q.user_id.clone(), library_id: q.library_id.clone() };
    let rows = scoped(&app, &user, &filter, move |c, scope| top(c, &scope.cond(), &kind, limit, rank)).await?;
    Ok(Json(json!({ "rows": rows })))
}

pub async fn heatmap_handler(State(app): State<App>, user: AuthUser, Query(q): Query<FilterQuery>) -> ApiResult {
    Ok(Json(scoped(&app, &user, &q, |c, scope| heatmap(c, &scope.cond())).await?))
}

/// The hardware a transcode used, as the Playback page names it: Jellyfin's "none" (it said software) and nothing (an older
/// server that did not say) are both Software there.
const HW_ACCEL_SQL: &str = "CASE WHEN COALESCE(json_extract(p.transcode, '$.hw_accel'), 'none') = 'none' THEN 'Software' ELSE json_extract(p.transcode, '$.hw_accel') END";

/// Video plays in the language their title was made in (`original`) and those in another (`another`), in that order; a
/// play whose title or selected track names no language is in neither, and an empty list is nothing to compare. A show's
/// language goes before its episode's own, which the metadata providers often have wrong.
fn original_audio(c: &Connection, cond: &Cond) -> Result<Vec<Value>> {
    let sql = format!(
        "SELECT COALESCE(sh.original_language, i.original_language), p.audio_language, COUNT(*), COALESCE(SUM(p.duration_s), 0)
         FROM visible_playbacks p LEFT JOIN items i ON i.id = p.item_id LEFT JOIN items sh ON sh.id = COALESCE(p.series_id, i.series_id) {} GROUP BY 1, 2",
        cond.with_raw("p.video_codec IS NOT NULL AND p.audio_language IS NOT NULL").sql()
    );
    let mut sums = [(0i64, 0i64); 2];
    let mut st = c.prepare_cached(&sql)?;
    let mut rows = st.query(params_from_iter(&cond.args))?;
    while let Some(r) = rows.next()? {
        let (made_in, heard): (Option<String>, String) = (r.get(0)?, r.get(1)?);
        let (Some(made_in), Some(heard)) = (made_in, media::language_code(&heard)) else { continue };
        let sum = &mut sums[usize::from(made_in != heard)];
        sum.0 += r.get::<_, i64>(2)?;
        sum.1 = sum.1.saturating_add(r.get(3)?);
    }
    Ok(["original", "another"].into_iter().zip(sums).filter(|(_, (plays, _))| *plays > 0).map(|(name, (plays, watch_s))| json!({ "name": name, "plays": plays, "watch_s": watch_s })).collect())
}

pub async fn playback(State(app): State<App>, user: AuthUser, Query(q): Query<FilterQuery>) -> ApiResult {
    let out = scoped(&app, &user, &q, |c, scope| {
        let cond = scope.cond();
        let video = cond.with_raw("p.video_codec IS NOT NULL");
        let video_transcode = cond.with_raw("p.play_method = 'Transcode' AND json_extract(p.transcode, '$.is_video_direct') = 0");
        Ok(json!({
            "methods": buckets(c, &cond, "p.play_method", "", 12)?,
            "transcode_reasons": buckets(c, &cond.with_raw("p.transcode IS NOT NULL"), "j.value", ", json_each(p.transcode, '$.reasons') j", 12)?,
            "hw_accel": buckets(c, &video_transcode, HW_ACCEL_SQL, "", 12)?,
            "video_codecs": buckets(c, &cond, "UPPER(p.video_codec)", "", 12)?,
            "audio_codecs": buckets(c, &cond, "UPPER(p.audio_codec)", "", 12)?,
            "resolutions": buckets(c, &cond, RESOLUTION_SQL, "", 12)?,
            "video_ranges": buckets(c, &video, "p.video_range", "", 12)?,
            "containers": buckets(c, &cond, "LOWER(p.container)", "", 12)?,
            "audio_channels": buckets(c, &cond, CHANNELS_SQL, "", 12)?,
            "clients": buckets(c, &cond, "p.client", "", 12)?,
            "subtitles": buckets(c, &video, "COALESCE(p.subtitle_language, 'None')", "", 12)?,
            "original_audio": original_audio(c, &cond)?,
        }))
    })
    .await?;
    Ok(Json(out))
}

// ---------------------------------------------------------------- users

/// The users list's statement; with `one`, a single person's row, which then reads only that person's plays (the outer
/// `WHERE` does not reach into the grouped subqueries). Arguments: the scope's, then the person three times when `one`.
/// `min_play_s`: the last play is one long enough to count, as everywhere else; it is all-time, so the rest of `cond` (the
/// window) is not its.
fn user_rows_sql(cond: &str, one: bool, min_play_s: i64) -> String {
    let (filter, theirs) = if one { ("WHERE u.id = ?", if cond.is_empty() { "WHERE p.user_id = ?" } else { "AND p.user_id = ?" }) } else { ("", "") };
    let last: Vec<String> = [one.then(|| "user_id = ?".to_string()), (min_play_s > 0).then(|| format!("duration_s >= {min_play_s}"))].into_iter().flatten().collect();
    let only_theirs = if last.is_empty() { String::new() } else { format!("WHERE {}", last.join(" AND ")) };
    format!(
        "SELECT u.id, u.name, u.is_admin, u.is_disabled, u.removed, (u.image_tag IS NOT NULL) AS has_image,
                u.last_login_at, u.last_activity_at,
                COALESCE(s.plays, 0) AS plays, COALESCE(s.watch_s, 0) AS watch_s, l.last_played_at,
                CASE WHEN l.series_name IS NOT NULL AND l.item_type = 'Episode' THEN l.series_name || ' · ' || l.item_name ELSE l.item_name END AS last_item_name,
                l.item_id AS last_item_id, l.client AS last_client, l.device_name AS last_device, l.remote_ip AS last_ip,
                EXISTS (SELECT 1 FROM items i WHERE i.id = l.item_id AND i.removed = 0) AS last_item_exists
         FROM users u
         LEFT JOIN (SELECT p.user_id, COUNT(*) AS plays, SUM(p.duration_s) AS watch_s FROM visible_playbacks p {cond} {theirs} GROUP BY p.user_id) s ON s.user_id = u.id
         -- The last play's own columns beside MAX(): SQLite takes a plain column from the row that holds the maximum.
         LEFT JOIN (SELECT user_id, MAX(ended_at) AS last_played_at, item_id, item_name, series_name, item_type, client, device_name, remote_ip
                    FROM visible_playbacks {only_theirs} GROUP BY user_id) l ON l.user_id = u.id
         {filter}
         ORDER BY watch_s DESC, u.name COLLATE NOCASE"
    )
}

fn user_rows(conn: &Connection, scope: &Scope, only: Option<&str>) -> Result<Vec<Value>> {
    let cond = scope.cond();
    let mut args = cond.args.clone();
    if let Some(id) = only {
        for _ in 0..3 {
            args.push(id.to_string().into());
        }
    }
    let sql = user_rows_sql(&cond.sql(), only.is_some(), scope.min_play_s);
    let see_network = scope.perms.see_network;
    Ok(rows_json(conn, &sql, &args)?
        .into_iter()
        .map(|mut m| {
            // Where somebody last played from is an address, and addresses are see_network's.
            if !see_network {
                m.insert("last_ip".into(), Value::Null);
            }
            Value::Object(m)
        })
        .collect())
}

pub async fn users(State(app): State<App>, user: AuthUser, Query(q): Query<FilterQuery>) -> ApiResult {
    // The list is about everyone: a user filter from the URL would only blank out the others.
    let q = FilterQuery { user_id: None, ..q };
    let me = (!user.perms.see_everyone).then(|| user.id.clone());
    let rows = scoped(&app, &user, &q, move |c, scope| {
        let everyone = Scope { user_ids: vec![], ..scope.clone() };
        user_rows(c, &everyone, me.as_deref())
    })
    .await?;
    Ok(Json(json!({ "users": rows })))
}

/// The devices somebody played on. The id is `see_network`'s, as in every play (`decorate_play`).
fn user_devices(c: &Connection, cond: &Cond, see_network: bool) -> Result<Vec<Map<String, Value>>> {
    let mut rows = rows_json(
        c,
        &format!(
            "SELECT p.device_id, MAX(p.device_name) AS device_name, MAX(p.client) AS client, MAX(p.app_version) AS app_version,
                    COUNT(*) AS plays, MAX(p.ended_at) AS last_seen
             FROM visible_playbacks p {} GROUP BY COALESCE(p.device_id, p.device_name) ORDER BY last_seen DESC LIMIT 50",
            cond.sql()
        ),
        &cond.args,
    )?;
    if !see_network {
        for d in &mut rows {
            d.insert("device_id".into(), Value::Null);
        }
    }
    Ok(rows)
}

pub async fn user_detail(State(app): State<App>, user: AuthUser, Path(id): Path<String>, Query(q): Query<FilterQuery>) -> ApiResult {
    let id = crate::ids::asked(&id);
    if !user.perms.see_everyone && user.id != id {
        return Err(ApiError::not_permitted("see other people's statistics"));
    }
    let q = FilterQuery { user_id: Some(id.clone()), ..q };
    // Own page or permitted: let the scope follow the id in the URL. Everything else keeps the caller's permissions.
    let as_viewer = AuthUser { perms: crate::auth::Perms { see_everyone: true, ..user.perms }, ..user.clone() };
    let see_network = user.perms.see_network;
    let out = scoped(&app, &as_viewer, &q, move |c, scope| {
        let list_scope = Scope { user_ids: vec![], ..scope.clone() };
        let Some(u) = user_rows(c, &list_scope, Some(&id))?.into_iter().next() else { return Ok(None) };
        let cond = scope.cond();
        let mut t = totals(c, &cond)?;
        let kinds = kinds(c, &cond)?;
        if let Some(obj) = t.as_object_mut() {
            obj.extend(kinds);
            obj.remove("active_users");
        }
        let (series, bucket) = daily(c, scope, &cond)?;
        let devices = user_devices(c, &cond, see_network)?;
        let ips: Vec<Value> = if see_network {
            let ipc = cond.with_raw("p.remote_ip IS NOT NULL");
            rows_json(
                c,
                &format!(
                    "SELECT p.remote_ip AS ip, COUNT(*) AS plays, MIN(p.started_at) AS first_seen, MAX(p.ended_at) AS last_seen
                     FROM visible_playbacks p {} GROUP BY p.remote_ip ORDER BY last_seen DESC LIMIT 100",
                    ipc.sql()
                ),
                &ipc.args,
            )?
            .into_iter()
            .map(|mut m| {
                let local = m.get("ip").and_then(Value::as_str).and_then(|ip| crate::network::classify(c, ip).ok().flatten()).unwrap_or(false);
                m.insert("is_local".into(), json!(local));
                Value::Object(m)
            })
            .collect()
        } else {
            vec![]
        };
        Ok(Some(json!({
            "user": u, "totals": t, "daily": series, "bucket": bucket,
            "heatmap": heatmap(c, &cond)?,
            "top_series": top(c, &cond, "series", 8, Rank::Watch)?,
            "top_movies": top(c, &cond, "movies", 8, Rank::Watch)?,
            "clients": buckets(c, &cond, "p.client", "", 8)?,
            "methods": buckets(c, &cond, "p.play_method", "", 8)?,
            "genres": genre_buckets(c, &cond)?,
            "jellyfin": jellyfin_flags(c, &id)?,
            // Streaks are about the whole history, whatever time range the page is showing.
            "streaks": crate::profile::streaks(c, &id, scope.min_play_s)?,
            "devices": devices, "ips": ips,
        })))
    })
    .await?;
    out.map(Json).ok_or_else(|| ApiError::not_found("User"))
}

// ---------------------------------------------------------------- libraries & items

fn library_rows(conn: &Connection, scope: &Scope, only: Option<&str>) -> Result<Vec<Value>> {
    let cond = scope.cond();
    // Only what the caller may see (`access.rs`): the libraries Jellyfin opens to them, and their titles in each.
    let (libraries, libraries_args) = scope.access.libraries_sql("l");
    let (titles, titles_args) = scope.access.items_sql("items");
    // In the order the statement reads them: its titles, its plays (the scope's own first), the library.
    // A removed library is listed by its history: for whoever may see only themselves, their own.
    let whose = if scope.perms.see_everyone { None } else { scope.user_ids.first() };
    let mut args: Vec<SqlValue> = only.map(|id| id.to_string().into()).into_iter().collect();
    args.extend(titles_args);
    args.extend(cond.args.iter().cloned());
    match only {
        Some(id) => args.extend([id.to_string().into(), id.to_string().into()]),
        None => args.extend(whose.map(|u| u.clone().into())),
    }
    args.extend(libraries_args);
    let sql = library_rows_sql(&cond.sql(), only.is_some(), whose.is_some()).replace("{SEEN_TITLES}", &titles).replace("{SEEN_LIBRARIES}", &libraries);
    Ok(rows_json(conn, &sql, &args)?.into_iter().map(Value::Object).collect())
}

fn library_rows_sql(cond: &str, one: bool, own_history: bool) -> String {
    // A library that was deleted in Jellyfin and never had a single play is just noise in the list.
    // (It stays reachable by id, and one with history stays listed, marked as removed.) With `own_history`, the history
    // is one person's, the last argument.
    let filter = match (one, own_history) {
        (true, _) => "WHERE l.id = ?",
        (false, false) => "WHERE (l.removed = 0 OR EXISTS (SELECT 1 FROM visible_playbacks x WHERE x.library_id = l.id))",
        (false, true) => "WHERE (l.removed = 0 OR EXISTS (SELECT 1 FROM visible_playbacks x WHERE x.library_id = l.id AND x.user_id = ?))",
    };
    // One library's page reads its own titles and plays: a subquery is not narrowed by the WHERE outside it.
    let (its_items, its_plays) = match (one, cond.is_empty()) {
        (false, _) => ("", ""),
        (true, true) => ("AND library_id = ?", "WHERE p.library_id = ?"),
        (true, false) => ("AND library_id = ?", "AND p.library_id = ?"),
    };
    format!(
        "SELECT l.id, l.name, l.collection_type, l.removed,
                COALESCE(c.item_count, 0) AS item_count, COALESCE(c.movie_count, 0) AS movie_count, COALESCE(c.series_count, 0) AS series_count,
                COALESCE(c.season_count, 0) AS season_count, COALESCE(c.episode_count, 0) AS episode_count,
                COALESCE(c.artist_count, 0) AS artist_count, COALESCE(c.album_count, 0) AS album_count, COALESCE(c.track_count, 0) AS track_count,
                COALESCE(c.size_bytes, 0) AS size_bytes,
                COALESCE(s.plays, 0) AS plays, COALESCE(s.watch_s, 0) AS watch_s, s.last_played_at,
                s.last_item_id, s.last_item_name, s.last_series_name, s.last_item_type,
                EXISTS (SELECT 1 FROM items x WHERE x.id = s.last_item_id AND x.removed = 0) AS last_item_exists
         FROM libraries l
         LEFT JOIN (SELECT library_id,
                           SUM(type IN ('Movie', 'Series', 'Audio', 'MusicVideo', 'Video', 'Book', 'AudioBook')) AS item_count,
                           SUM(type = 'Movie') AS movie_count, SUM(type = 'Series') AS series_count, SUM(type = 'Season') AS season_count,
                           SUM(type = 'Episode') AS episode_count, SUM(type = 'MusicAlbum') AS album_count, SUM(type = 'Audio') AS track_count,
                           -- The library read brings no artist items: the artists are the album artists its tracks name.
                           COUNT(DISTINCT CASE WHEN type = 'Audio' THEN album_artist END) AS artist_count,
                           CASE WHEN COUNT(size_bytes) > 0 THEN CAST(TOTAL(size_bytes) AS INTEGER) END AS size_bytes
                    FROM items WHERE removed = 0 {its_items} AND {{SEEN_TITLES}} GROUP BY library_id) c ON c.library_id = l.id
         -- The last play's own columns beside MAX(): SQLite takes a plain column from the row that holds the maximum.
         LEFT JOIN (SELECT p.library_id, COUNT(*) AS plays, SUM(p.duration_s) AS watch_s, MAX(p.ended_at) AS last_played_at,
                           p.item_id AS last_item_id, p.item_name AS last_item_name, p.series_name AS last_series_name, p.item_type AS last_item_type
                    FROM visible_playbacks p {cond} {its_plays} GROUP BY p.library_id) s ON s.library_id = l.id
         {filter} AND {{SEEN_LIBRARIES}}
         ORDER BY l.removed, watch_s DESC, l.name COLLATE NOCASE"
    )
}

const ITEM_CARD: &str = "SELECT i.id, i.name, i.type, i.production_year AS year,
    COALESCE(i.album_artist, i.series_name, CAST(i.production_year AS TEXT)) AS sub, i.id AS image_item_id, i.date_created FROM items i";

pub async fn libraries(State(app): State<App>, user: AuthUser, Query(q): Query<FilterQuery>) -> ApiResult {
    let q = FilterQuery { library_id: None, ..q };
    let rows = scoped(&app, &user, &q, |c, scope| library_rows(c, scope, None)).await?;
    Ok(Json(json!({ "libraries": rows })))
}

pub async fn library_detail(State(app): State<App>, user: AuthUser, Path(id): Path<String>, Query(q): Query<FilterQuery>) -> ApiResult {
    let id = crate::ids::asked(&id);
    let q = FilterQuery { library_id: Some(id.clone()), ..q };
    let out = scoped(&app, &user, &q, move |c, scope| {
        let list_scope = Scope { library_id: None, ..scope.clone() };
        let Some(lib) = library_rows(c, &list_scope, Some(&id))?.into_iter().next() else { return Ok(None) };
        let cond = scope.cond();
        let (series, bucket) = daily(c, scope, &cond)?;
        let (seen, seen_args) = scope.access.items_sql("i");
        let recent = rows_json(
            c,
            &format!("{ITEM_CARD} WHERE i.library_id = ?1 AND i.removed = 0 AND i.type IN ('Movie', 'Series', 'MusicAlbum', 'Video', 'MusicVideo', 'Book', 'AudioBook') AND {seen} ORDER BY i.date_created DESC LIMIT 18"),
            &std::iter::once(id.clone().into()).chain(seen_args).collect::<Vec<_>>(),
        )?;
        Ok(Some(json!({
            "library": lib, "top": top(c, &cond, "library_items", 10, Rank::Watch)?,
            "recently_added": recent, "daily": series, "bucket": bucket,
        })))
    })
    .await?;
    out.map(Json).ok_or_else(|| ApiError::not_found("Library"))
}

/// How many of a show's or a season's episodes can be played in each language: what tells a complete dub from one
/// that stops after season one. A show or a season has no tracks of its own; anything else answers `None`, as does
/// one without a file.
fn language_coverage(c: &Connection, item_type: &str, id: &str, access: &crate::access::Access) -> Result<Option<Value>> {
    let parent = match item_type {
        "Series" => "e.series_id",
        "Season" => "e.season_id",
        _ => return Ok(None),
    };
    let (seen, seen_args) = access.items_sql("e");
    let sql = format!("SELECT e.audio_languages, e.subtitle_languages FROM items e WHERE {parent} = ? AND e.type = 'Episode' AND e.removed = 0 AND e.size_bytes IS NOT NULL AND {seen}");
    let args: Vec<SqlValue> = std::iter::once(id.to_string().into()).chain(seen_args).collect();
    let languages = |raw: Option<String>| -> Vec<String> { raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default() };
    let files: Vec<(Vec<String>, Vec<String>)> =
        c.prepare_cached(&sql)?.query_map(params_from_iter(args.iter()), |r| Ok((languages(r.get(0)?), languages(r.get(1)?))))?.collect::<Result<_, _>>()?;
    if files.is_empty() {
        return Ok(None);
    }
    let total = files.len();
    let per = |counts: Vec<(String, i64)>| -> Vec<Value> { counts.into_iter().map(|(code, episodes)| json!({ "code": code, "episodes": episodes })).collect() };
    let audio = per(media::language_counts(files.iter().map(|f| f.0.as_slice())));
    let subtitles = per(media::language_counts(files.iter().map(|f| f.1.as_slice())));
    Ok(Some(json!({ "episodes": total, "audio": audio, "subtitles": subtitles })))
}

/// Where people open Jellyfin: the address an administrator gave, else the one FinStats connects to.
pub(crate) fn jellyfin_base(app: &App, is_admin: bool) -> Option<String> {
    link_base(&app.settings().jellyfin_public_url, app.config.read().unwrap().as_ref().map(|c| c.url.clone()), is_admin)
}

/// Where a link into Jellyfin points: the address given for people to open it at, else, for an administrator only, the
/// one FinStats reads it at, which is often inside the house and shown to nobody else (`/api/outbound`, `/auth/me`).
fn link_base(public: &str, inside: Option<String>, is_admin: bool) -> Option<String> {
    Some(public.trim().to_string()).filter(|u| !u.is_empty()).or(inside.filter(|_| is_admin))
}

/// Who Jellyfin says has played a title (for a series, at least one of its episodes), `only` one person when named, with
/// the heart of whoever likes it. Jellyfin keeps a favourite in the same row, played or not: alone it is not a play.
fn played_by(c: &Connection, id: &str, only: Option<&str>) -> Result<Vec<Map<String, Value>>> {
    rows_json(
        c,
        "SELECT ui.user_id, COALESCE(u.name, 'Unknown') AS user_name, MAX(ui.last_played_at) AS last_played_at,
                MAX(ui.is_favorite) AS is_favorite
         FROM user_items ui LEFT JOIN users u ON u.id = ui.user_id
         WHERE (ui.item_id = ?1 OR ui.item_id IN (SELECT id FROM items WHERE series_id = ?1)) AND (?2 IS NULL OR ui.user_id = ?2)
         GROUP BY ui.user_id HAVING MAX(ui.played) = 1 ORDER BY last_played_at DESC",
        &[id.to_string().into(), only.map(str::to_string).into()],
    )
}

pub async fn item_detail(State(app): State<App>, user: AuthUser, Path(id): Path<String>, Query(q): Query<FilterQuery>) -> ApiResult {
    let id = crate::ids::asked(&id);
    let (caller, min_play) = (user.id.clone(), app.settings().min_play_s.max(120));
    let jellyfin_base = jellyfin_base(&app, user.sees_connections());
    let out = scoped(&app, &user, &q, move |c, scope| {
        // A title Jellyfin does not let the caller see is not there, as one that does not exist is not.
        if !scope.access.may_see_item(c, &id)? {
            return Ok(None);
        }
        let mut requested: Option<Value> = None;
        let item = one_json(
            c,
            "SELECT i.id, i.name, i.type, i.production_year AS year, i.overview, i.genres, i.community_rating, i.official_rating,
                    i.runtime_s, i.premiere_date, i.date_created, i.library_id, l.name AS library_name, i.removed,
                    i.series_id, i.series_name, i.parent_index_number AS season_number, i.index_number AS episode_number,
                    i.album, i.album_artist, i.container, i.size_bytes, i.bitrate, i.path,
                    i.video_codec, i.width, i.height, i.video_range, i.audio_codec, i.audio_channels,
                    i.bit_depth, i.framerate, i.studios, i.provider_ids, i.audio_languages, i.subtitle_languages,
                    COALESCE((SELECT sh.original_language FROM items sh WHERE sh.id = i.series_id), i.original_language) AS original_language,
                    (i.image_tag IS NOT NULL) AS has_image, (i.backdrop_tag IS NOT NULL) AS has_backdrop
             FROM items i LEFT JOIN libraries l ON l.id = i.library_id WHERE i.id = ?1",
            &[id.clone().into()],
        )?;
        // Deleted before FinStats ever saw it, but it still has history: describe it from its plays.
        let item = match item {
            Some(i) => Some(i),
            None => removed_title(c, &id, (!scope.perms.see_everyone).then_some(caller.as_str()))?,
        };
        let Some(mut item) = item else { return Ok(None) };
        let video = media::video_label(text(&item, "video_codec").as_deref(), num(&item, "width"), num(&item, "height"), text(&item, "video_range").as_deref());
        let audio = media::audio_label(text(&item, "audio_codec").as_deref(), num(&item, "audio_channels"), None);
        item.insert("video".into(), json!(video));
        item.insert("audio".into(), json!(audio));
        for k in ["video_codec", "width", "height", "video_range", "audio_codec", "audio_channels"] {
            item.remove(k);
        }
        let provider_ids = item.remove("provider_ids");
        let external = external_links(item.get("type").and_then(Value::as_str), provider_ids);
        item.insert("external".into(), json!(external));
        // A title Jellyfin no longer has has no page there to open.
        let open = item.get("removed").and_then(Value::as_bool) != Some(true);
        item.insert("jellyfin_link".into(), json!(jellyfin_base.as_deref().filter(|_| open).map(|b| crate::jellyfin::web_link(b, &id))));
        if item.get("studios").is_none_or(Value::is_null) {
            item.insert("studios".into(), json!([]));
        }
        if !scope.perms.see_server {
            item.insert("path".into(), Value::Null);
        }

        let is_series = item.get("type").and_then(Value::as_str) == Some("Series");
        let cond = scope.cond().with(if is_series { "p.series_id = ?" } else { "p.item_id = ?" }, id.clone());
        let totals = one_json(
            c,
            &format!(
                "SELECT COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s, COUNT(DISTINCT p.user_id) AS users,
                        MAX(p.ended_at) AS last_played_at FROM visible_playbacks p {}",
                cond.sql()
            ),
            &cond.args,
        )?;
        let watchers = watchers(c, &cond)?;

        // Where plays of a film or an episode stopped; a show's episodes each have their own page for it.
        let insights = if matches!(item.get("type").and_then(Value::as_str), Some("Movie") | Some("Episode")) {
            item_insights(c, &cond, item.get("runtime_s").and_then(Value::as_i64))?
        } else {
            Value::Null
        };

        let seasons = if is_series { series_seasons(c, &cond, &scope.access, &id, item.get("removed").and_then(Value::as_bool).unwrap_or(false))? } else { vec![] };
        // A show or a season has no tracks of its own: say how many of its episodes have each language,
        // which is what tells a complete dub from one that stops after season one.
        let item_type = item.get("type").and_then(Value::as_str).unwrap_or("").to_string();
        let item_type = item_type.as_str();
        if let Some(coverage) = language_coverage(c, item_type, &id, &scope.access)? {
            item.insert("language_coverage".into(), coverage);
        }
        // Who asked for it, when it arrived: only for the caller's own request, or for someone who may see everyone.
        if matches!(item_type, "Series" | "Movie")
            && let Some(mut request) = crate::pipeline::request_for_item(c, &id, scope.perms.see_everyone, &caller, min_play)?
        {
            requested = Some(std::mem::take(&mut request));
        }
        // What Sonarr or Radarr expect next for this title. About the title, not about people.
        if matches!(item_type, "Series" | "Movie") {
            let next = crate::pipeline::upcoming_for_item(c, &id)?;
            if !next.is_empty() {
                item.insert("upcoming".into(), json!(next));
            }
        }
        let (series, bucket) = daily(c, scope, &cond)?;
        // Jellyfin's own flags. For a series: anyone who has finished at least one episode.
        // Without "see everyone" the scope is exactly the caller, so there is one id to pin to.
        let only = scope.user_ids.first().filter(|_| !scope.perms.see_everyone);
        let played_by = played_by(c, &id, only.map(String::as_str))?;
        // Cast and crew are kept per film and show; an episode or season answers with its show's.
        let credited = item.get("series_id").and_then(Value::as_str).filter(|_| !is_series).map(str::to_string).unwrap_or_else(|| id.clone());
        let people = rows_json(
            c,
            "SELECT person_id AS id, name, kind, role, has_image FROM item_people WHERE item_id = ?1 ORDER BY (kind = 'Actor'), sort",
            &[credited.into()],
        )?;
        Ok(Some(json!({ "item": item, "request": requested, "totals": totals, "watchers": watchers, "insights": insights, "seasons": seasons, "daily": series, "bucket": bucket, "played_by": played_by, "people": people })))
    })
    .await?;
    let mut out = out.ok_or_else(|| ApiError::not_found("Item"))?;
    // How far along it is lives in memory, not in the database.
    if !out["request"].is_null() {
        let mut request = out["request"].take();
        crate::downloads::attach_progress(&app, &mut request);
        out["item"]["request"] = request;
    }
    if let Some(o) = out.as_object_mut() {
        o.remove("request");
    }
    Ok(Json(out))
}

// ---------------------------------------------------------------- v1.8: playback insights
//
// Where a title loses its viewers, drawn from where each play stopped. A stop is `position_s` for a
// play FinStats recorded itself and `duration_s` for an imported one (a tracker keeps how long it ran,
// not where it was; the play is taken to have started at 0:00), and the two are never mixed silently:
// every curve carries how many stops were measured and how many estimated.

/// A curve is only a shape once there is more than an anecdote to draw it from.
pub(crate) const MIN_CURVE_PLAYS: i64 = 3;
/// The widest a bucket gets, in seconds; a curve has at most sixty of them.
const BUCKET_LADDER: [i64; 6] = [30, 60, 120, 300, 600, 900];

/// The bucket, in seconds, that keeps a runtime to sixty points or fewer: half a minute for a short
/// episode, two minutes for a film, and whole minutes beyond the ladder for anything longer.
fn bucket_width(runtime_s: i64) -> i64 {
    BUCKET_LADDER.iter().copied().find(|w| runtime_s <= w * 60).unwrap_or_else(|| (runtime_s + 3599) / 3600 * 60)
}

/// How many buckets a runtime takes at this width.
fn bucket_count(runtime_s: i64, bucket_s: i64) -> usize {
    ((runtime_s.max(1) + bucket_s - 1) / bucket_s).max(1) as usize
}

/// The share of plays still going at each bucket edge, from the start (everyone) to the runtime. A
/// stop past the runtime counts as finished; one before the first edge is gone by it.
fn retention_curve(stops: &[i64], runtime_s: i64, bucket_s: i64) -> Vec<f64> {
    let n = bucket_count(runtime_s, bucket_s);
    (0..=n)
        .map(|k| {
            let edge = (k as i64 * bucket_s).min(runtime_s);
            if stops.is_empty() { 0.0 } else { ((stops.iter().filter(|&&s| s >= edge).count() as f64 / stops.len() as f64) * 1000.0).round() / 1000.0 }
        })
        .collect()
}

/// How many of the positions fall in each bucket; the end, and anything past it, belongs to the last.
fn histogram(positions: &[i64], runtime_s: i64, bucket_s: i64) -> Vec<i64> {
    let n = bucket_count(runtime_s, bucket_s);
    let mut out = vec![0; n];
    for &p in positions {
        let i = ((p.max(0) / bucket_s) as usize).min(n - 1);
        out[i] += 1;
    }
    out
}

/// The shape of where plays of one film or episode stopped, or `null` when there is no runtime to draw
/// it on or fewer than [`MIN_CURVE_PLAYS`] plays in scope. `cond` already names the item and the caller's scope.
fn item_insights(c: &Connection, cond: &Cond, runtime_s: Option<i64>) -> Result<Value> {
    let ended = cond.with_raw("p.active = 0");
    let runtime = match runtime_s.filter(|r| *r > 0) {
        Some(r) => r,
        None => c
            .query_row(&format!("SELECT MAX(p.runtime_s) FROM visible_playbacks p {}", ended.sql()), params_from_iter(ended.args.iter()), |r| r.get::<_, Option<i64>>(0))?
            .unwrap_or(0),
    };
    if runtime <= 0 {
        return Ok(Value::Null);
    }
    let mut stmt = c.prepare(&format!(
        "SELECT MAX(0, MIN(?, COALESCE({STOP_S}, 0))) AS stop_s, {STOP_MEASURED} AS measured
         FROM visible_playbacks p {}",
        ended.sql()
    ))?;
    let mut args: Vec<SqlValue> = vec![runtime.into()];
    args.extend(ended.args.iter().cloned());
    let rows: Vec<(i64, bool)> = stmt.query_map(params_from_iter(args.iter()), |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    if (rows.len() as i64) < MIN_CURVE_PLAYS {
        return Ok(Value::Null);
    }
    let stops: Vec<i64> = rows.iter().map(|r| r.0).collect();
    let measured = rows.iter().filter(|r| r.1).count();
    let bucket_s = bucket_width(runtime);
    // Events exist only for plays FinStats recorded itself, so these two are counted over those. A
    // rewind is a seek that landed before where it left from, counted where it landed; a switch-on
    // is a play's first subtitle change when it is to a track rather than to "Off"; the state before
    // the first change is never an event, so a later language change is not a second switch-on.
    let positions = |sql: &str| -> Result<Vec<i64>> {
        let mut stmt = c.prepare(&format!("SELECT e.position_s FROM visible_playbacks p JOIN playback_events e ON e.playback_id = p.id {} AND {sql}", ended.sql()))?;
        let out = stmt.query_map(params_from_iter(ended.args.iter()), |r| r.get::<_, Option<i64>>(0))?.filter_map(Result::transpose).collect::<Result<_, _>>()?;
        Ok(out)
    };
    let rewinds = positions("e.kind = 'seek' AND e.from_s IS NOT NULL AND e.position_s IS NOT NULL AND e.from_s > e.position_s")?;
    let subtitles = positions(
        "e.kind = 'subtitle' AND e.detail IS NOT NULL AND e.detail <> 'Off' AND e.position_s IS NOT NULL
         AND e.id = (SELECT MIN(o.id) FROM playback_events o WHERE o.playback_id = p.id AND o.kind = 'subtitle')",
    )?;
    Ok(json!({
        "runtime_s": runtime,
        "bucket_s": bucket_s,
        "plays": rows.len(),
        "measured": measured,
        "estimated": rows.len() - measured,
        "curve": retention_curve(&stops, runtime, bucket_s),
        "rewinds": histogram(&rewinds, runtime, bucket_s),
        "subtitles": histogram(&subtitles, runtime, bucket_s),
    }))
}

/// A show's episodes, season by season, each with its plays in scope, who started it and how many of
/// those plays finished (stopped at 90 % of the runtime or later). "Everyone quits episode three" is
/// people who never press play on episode four, which is what `users` in episode order shows. An episode `access` may
/// not see is not among them, as its own page is not there.
fn series_seasons(c: &Connection, cond: &Cond, access: &crate::access::Access, series_id: &str, series_removed: bool) -> Result<Vec<Value>> {
    let mut args = cond.args.clone();
    args.push(series_id.to_string().into());
    let (seen, seen_args) = access.items_sql("e");
    args.extend(seen_args);
    let eps = rows_json(
        c,
        &format!(
            "SELECT e.id, e.name, e.index_number AS episode_number, e.parent_index_number AS season_number, e.season_id,
                    COALESCE(sn.name, 'Season ' || COALESCE(e.parent_index_number, '?')) AS season_name,
                    e.runtime_s, e.audio_languages, COALESCE(s.plays, 0) AS plays, COALESCE(s.watch_s, 0) AS watch_s,
                    COALESCE(s.users, 0) AS users, COALESCE(s.finished, 0) AS finished
             FROM items e
             LEFT JOIN items sn ON sn.id = e.season_id
             LEFT JOIN (SELECT p.item_id, COUNT(*) AS plays, SUM(p.duration_s) AS watch_s, COUNT(DISTINCT p.user_id) AS users,
                               SUM(COALESCE(p.runtime_s, 0) > 0 AND {STOP_S} >= 0.9 * p.runtime_s) AS finished
                        FROM visible_playbacks p {} GROUP BY p.item_id) s ON s.item_id = e.id
             WHERE e.series_id = ? AND e.type = 'Episode' AND (e.removed = 0 OR {series_removed}) AND {seen}
             ORDER BY COALESCE(e.parent_index_number, 9999), COALESCE(e.index_number, 9999), e.name",
            cond.sql(),
            series_removed = if series_removed { 1 } else { 0 },
        ),
        &args,
    )?;
    let mut seasons: Vec<Value> = vec![];
    for mut e in eps {
        let key = e.get("season_id").cloned().unwrap_or(Value::Null);
        let season_number = e.get("season_number").cloned().unwrap_or(Value::Null);
        let season_name = e.remove("season_name").unwrap_or(Value::Null);
        e.remove("season_id");
        e.remove("season_number");
        let same = seasons.last().is_some_and(|s: &Value| s["id"] == key && s["season_number"] == season_number);
        if !same {
            seasons.push(json!({ "id": key, "name": season_name, "season_number": season_number, "episodes": [] }));
        }
        if let Some(list) = seasons.last_mut().and_then(|s| s["episodes"].as_array_mut()) {
            list.push(Value::Object(e));
        }
    }
    Ok(seasons)
}

/// Files worth a look, from everyone's plays. The three lists are only built for a caller who may
/// see everyone: from one person's own plays they would be noise, and a title in "files nobody gets
/// into" is a fact about other people's viewing.
pub async fn file_signals(State(app): State<App>, user: AuthUser, Query(q): Query<FilterQuery>) -> ApiResult {
    let out = scoped(&app, &user, &q, file_signals_for).await?;
    Ok(Json(out))
}

/// The most-rewound query, with the caller's window in `where_sql`; on its own so a test can hold
/// its plan to the index over event kinds. A rewind is a seek that landed before where it left from.
fn rewound_sql(where_sql: &str) -> String {
    format!(
        "WITH r AS (SELECT e.playback_id, e.position_s FROM playback_events e WHERE e.kind = 'seek' AND e.from_s > e.position_s),
              -- the plays the caller asked about: the counts and the hot spot both come from these
              f AS MATERIALIZED (SELECT p.id, p.item_id, p.item_name, p.item_type, p.series_id, p.series_name FROM visible_playbacks p {where_sql})
         SELECT p.item_id AS id, COALESCE(i.name, MAX(p.item_name)) AS name, MAX(p.item_type) AS type, MAX(p.series_id) AS series_id, MAX(p.series_name) AS series_name,
                COUNT(DISTINCT p.id) AS plays, COUNT(r.playback_id) AS rewinds, ROUND(COUNT(r.playback_id) * 1.0 / COUNT(DISTINCT p.id), 2) AS per_play,
                (SELECT (r2.position_s / 60) * 60 FROM r r2 JOIN f p2 ON p2.id = r2.playback_id WHERE p2.item_id = p.item_id
                 GROUP BY 1 ORDER BY COUNT(*) DESC, 1 LIMIT 1) AS hot_s
         FROM f p LEFT JOIN r ON r.playback_id = p.id LEFT JOIN items i ON i.id = p.item_id
         GROUP BY p.item_id HAVING COUNT(DISTINCT p.id) >= 2 AND COUNT(r.playback_id) >= 3
         ORDER BY per_play DESC, rewinds DESC LIMIT 15"
    )
}

fn file_signals_for(c: &Connection, scope: &Scope) -> Result<Value> {
    if !scope.perms.see_everyone {
        return Ok(json!({ "broken": [], "rewound": [], "subtitled": [] }));
    }
    // A broken file is one nobody ever gets thirty seconds into, however many times it is tried: the
    // minimum play length is exactly what those plays never reach, so it does not apply here.
    let any = scope.cond_any_length().with_raw("p.item_type IN ('Movie', 'Episode') AND p.active = 0");
    let broken = rows_json(
        c,
        &format!(
            "SELECT p.item_id AS id, COALESCE(i.name, MAX(p.item_name)) AS name, MAX(p.item_type) AS type, MAX(p.series_id) AS series_id, MAX(p.series_name) AS series_name,
                    COUNT(*) AS plays, COUNT(DISTINCT p.user_id) AS users, MAX(p.duration_s) AS longest_s, MAX(p.started_at) AS last_tried_at,
                    json_group_array(DISTINCT p.client) FILTER (WHERE p.client IS NOT NULL) AS clients
             FROM visible_playbacks p LEFT JOIN items i ON i.id = p.item_id {}
             GROUP BY p.item_id HAVING COUNT(*) >= 3 AND MAX(p.duration_s) < 30
             ORDER BY plays DESC, last_tried_at DESC LIMIT 25",
            any.sql()
        ),
        &any.args,
    )?;
    // Rewinds and subtitle switch-ons exist only for plays FinStats recorded itself.
    let live = scope.cond().with_raw("p.source = 'live' AND p.item_type IN ('Movie', 'Episode') AND p.active = 0");
    let rewound = rows_json(c, &rewound_sql(&live.sql()), &live.args)?;
    // A play's first subtitle change, when it is to a track and within the first ten minutes: the
    // moment somebody found they could not follow the sound.
    let subtitled = rows_json(
        c,
        &format!(
            "WITH f AS (SELECT playback_id, MIN(id) AS first_id FROM playback_events WHERE kind = 'subtitle' GROUP BY playback_id),
                  o AS (SELECT f.playback_id, e.position_s FROM f JOIN playback_events e ON e.id = f.first_id
                        WHERE e.detail IS NOT NULL AND e.detail <> 'Off' AND e.position_s <= 600)
             SELECT p.item_id AS id, COALESCE(i.name, MAX(p.item_name)) AS name, MAX(p.item_type) AS type, MAX(p.series_id) AS series_id, MAX(p.series_name) AS series_name,
                    COUNT(DISTINCT p.id) AS plays, COUNT(o.playback_id) AS switched_on,
                    ROUND(COUNT(o.playback_id) * 1.0 / COUNT(DISTINCT p.id), 2) AS share, CAST(AVG(o.position_s) AS INTEGER) AS typical_s
             FROM visible_playbacks p LEFT JOIN o ON o.playback_id = p.id LEFT JOIN items i ON i.id = p.item_id {}
             GROUP BY p.item_id HAVING COUNT(o.playback_id) >= 2 ORDER BY share DESC, switched_on DESC LIMIT 15",
            live.sql()
        ),
        &live.args,
    )?;
    Ok(json!({ "broken": broken, "rewound": rewound, "subtitled": subtitled }))
}

/// One actor or director: what they are in, and how much of it was watched (within the caller's scope).
pub async fn person_detail(State(app): State<App>, user: AuthUser, Path(id): Path<String>, Query(q): Query<FilterQuery>) -> ApiResult {
    let id = crate::ids::asked(&id);
    let out = scoped(&app, &user, &q, move |c, scope| {
        // Only the titles the caller may see (`access.rs`); somebody in none of them is not there. A title the library no
        // longer holds at all has nothing of it to hide, as on its own page.
        let (seen, seen_args) = scope.access.items_sql("i");
        let seen = format!("(i.id IS NULL OR {seen})");
        let person = one_json(
            c,
            &format!(
                "SELECT ip.person_id AS id, MAX(ip.name) AS name, MAX(ip.has_image) AS has_image,
                        MAX(ip.kind = 'Actor') AS is_actor, MAX(ip.kind = 'Director') AS is_director, COUNT(DISTINCT ip.item_id) AS titles
                 FROM item_people ip LEFT JOIN items i ON i.id = ip.item_id WHERE ip.person_id = ?1 AND {seen} GROUP BY ip.person_id"
            ),
            &std::iter::once(id.clone().into()).chain(seen_args.iter().cloned()).collect::<Vec<_>>(),
        )?;
        let Some(person) = person else { return Ok(None) };

        // A person can act in and direct the same title; the subquery keeps a play from counting twice.
        const TITLE: &str = "COALESCE(p.series_id, p.item_id)";
        let cond = scope.cond().with(&format!("{TITLE} IN (SELECT item_id FROM item_people WHERE person_id = ?)"), id.clone());
        let totals = one_json(
            c,
            &format!(
                "SELECT COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s, COUNT(DISTINCT p.user_id) AS users,
                        COUNT(DISTINCT {TITLE}) AS titles_watched, MAX(p.ended_at) AS last_played_at FROM visible_playbacks p {}",
                cond.sql()
            ),
            &cond.args,
        )?;
        let mut args: Vec<SqlValue> = vec![id.clone().into()];
        args.extend(cond.args.iter().cloned());
        args.extend(seen_args);
        let titles = rows_json(
            c,
            &format!(
                "SELECT i.id, COALESCE(i.name, 'Unknown title') AS name, i.type, i.production_year AS year, COALESCE(i.removed, 1) AS removed,
                        ip.kinds, ip.role, COALESCE(s.plays, 0) AS plays, COALESCE(s.watch_s, 0) AS watch_s, s.last_played_at
                 FROM (SELECT item_id, GROUP_CONCAT(kind, ',') AS kinds, MAX(role) AS role FROM item_people WHERE person_id = ? GROUP BY item_id) ip
                 LEFT JOIN items i ON i.id = ip.item_id
                 LEFT JOIN (SELECT {TITLE} AS title_id, COUNT(*) AS plays, SUM(p.duration_s) AS watch_s, MAX(p.ended_at) AS last_played_at
                            FROM visible_playbacks p {} GROUP BY 1) s ON s.title_id = ip.item_id
                 WHERE {seen}
                 ORDER BY watch_s DESC, i.production_year DESC, name",
                cond.sql(),
            ),
            &args,
        )?;
        let watchers = watchers(c, &cond)?;
        Ok(Some(json!({ "person": person, "totals": totals, "titles": titles, "watchers": watchers })))
    })
    .await?;
    out.map(Json).ok_or_else(|| ApiError::not_found("Person"))
}

#[derive(Deserialize)]
pub struct SearchQuery {
    q: Option<String>,
    limit: Option<i64>,
}

pub async fn search(State(app): State<App>, user: AuthUser, Query(q): Query<SearchQuery>) -> ApiResult {
    let Some(query) = crate::fuzzy::Query::typed(q.q.as_deref().unwrap_or_default()) else {
        return Ok(Json(json!({ "items": [], "users": [], "people": [] })));
    };
    let limit = q.limit.unwrap_or(12).clamp(1, 50) as usize;
    let see_everyone = user.perms.see_everyone;
    let out = app
        .db
        .call(move |c| {
            // Only what Jellyfin lets the caller see (`access.rs`), titles and the people in them alike.
            let (may_see, may_see_args) = crate::access::Access::for_user(c, &user)?.items_sql("i");
            // Matching is done here rather than with LIKE: word by word, any order, accents and typos
            // forgiven. A library's worth of titles is a few thousand short strings, which is nothing.
            let mut scored: Vec<(i32, i32, Map<String, Value>)> = rows_json(
                c,
                &format!("{ITEM_CARD} WHERE i.removed = 0 AND i.type IN ('Movie', 'Series', 'MusicAlbum', 'Audio') AND {may_see}"),
                &may_see_args,
            )?
            .into_iter()
            .filter_map(|row| {
                let name = row.get("name").and_then(Value::as_str).unwrap_or_default();
                let kind = match row.get("type").and_then(Value::as_str) {
                    Some("Series") => 0,
                    Some("Movie") => 1,
                    Some("MusicAlbum") => 2,
                    _ => 3,
                };
                // Music is also found by its artist, films and shows by title only.
                let by_title = query.score(name);
                let by_artist = if kind >= 2 { row.get("sub").and_then(Value::as_str).and_then(|a| query.score(&format!("{a} {name}"))).map(|s| s - 150) } else { None };
                by_title.max(by_artist).map(|s| (s, kind, row))
            })
            .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then_with(|| a.2["name"].as_str().cmp(&b.2["name"].as_str())));
            let items: Vec<Value> = scored.into_iter().take(limit).map(|(_, _, row)| Value::Object(row)).collect();

            let users = if see_everyone {
                let mut found: Vec<(i32, Map<String, Value>)> = rows_json(c, "SELECT id, name FROM users ORDER BY removed, name COLLATE NOCASE", &[])?
                    .into_iter()
                    .filter_map(|u| query.score(u.get("name").and_then(Value::as_str).unwrap_or_default()).map(|s| (s, u)))
                    .collect();
                found.sort_by_key(|f| std::cmp::Reverse(f.0));
                found.into_iter().take(8).map(|(_, u)| Value::Object(u)).collect()
            } else {
                vec![]
            };
            // Cast and crew of what is in the library. Names are scored bare, and only the best few dozen are looked up
            // (counting every person's titles first took a third of a second on 10,000 people). More titles first among
            // equals: the lead of five shows before someone with the same name who appears once.
            let mut named: Vec<(i32, String)> = Vec::new();
            {
                let mut stmt = c.prepare("SELECT DISTINCT person_id, name FROM item_people")?;
                let mut rows = stmt.query([])?;
                while let Some(r) = rows.next()? {
                    if let Some(score) = query.score(r.get_ref(1)?.as_str().unwrap_or_default()) {
                        named.push((score, r.get(0)?));
                    }
                }
            }
            named.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            let mut seen = std::collections::HashSet::new();
            named.retain(|(_, id)| seen.insert(id.clone())); // one person under two spellings: the better match stays
            named.truncate(60);
            let mut people: Vec<(i32, i64, Map<String, Value>)> = Vec::new();
            for (score, id) in named {
                let found = one_json(
                    c,
                    &format!(
                        "SELECT ip.person_id AS id, MAX(ip.name) AS name, MAX(ip.has_image) AS has_image, MAX(ip.kind = 'Actor') AS is_actor,
                                MAX(ip.kind = 'Director') AS is_director, COUNT(DISTINCT ip.item_id) AS titles
                         FROM item_people ip JOIN items i ON i.id = ip.item_id AND i.removed = 0 WHERE ip.person_id = ?1 AND {may_see} GROUP BY ip.person_id"
                    ),
                    &std::iter::once(id.into()).chain(may_see_args.iter().cloned()).collect::<Vec<_>>(),
                )?;
                if let Some(p) = found {
                    people.push((score, p.get("titles").and_then(Value::as_i64).unwrap_or(0), p));
                }
            }
            people.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then_with(|| a.2["name"].as_str().cmp(&b.2["name"].as_str())));
            let people: Vec<Value> = people.into_iter().take(8).map(|(_, _, p)| Value::Object(p)).collect();
            Ok(json!({ "items": items, "users": users, "people": people }))
        })
        .await?;
    Ok(Json(out))
}

// ---------------------------------------------------------------- live & light status

/// Everybody's streams as the collector last saw them, with who watches with whom marked. Marked before anything is
/// filtered out: you may see who you are watching with, even if you can't see their streams.
/// Somebody who played the title just before this play began is looking, not watching (`groups::replayed`), which only
/// the history can say; a failed read keeps nobody back, as before it was asked.
pub async fn marked_live(app: &App) -> Vec<Value> {
    let mut sessions = app.live.read().unwrap().clone();
    let window_s = app.settings().group_window_s;
    let shown = sessions.clone();
    let replayed = app.db.call(move |c| crate::groups::replayed(c, &shown, window_s)).await.unwrap_or_default();
    crate::groups::mark_live_with(&mut sessions, window_s, &replayed);
    sessions
}

/// `/now-playing` as one person is answered it, by HTTP or by the live channel: the one place its narrowing is written.
pub fn now_playing_for(marked: &[Value], user: &AuthUser) -> Value {
    let mut sessions: Vec<Value> = marked.iter().filter(|s| user.perms.see_everyone || s["user_id"].as_str() == Some(user.id.as_str())).cloned().collect();
    for s in &mut sessions {
        // Companions by position too for everybody's view; only those who started with them for one's own, since a
        // position anybody may seek to told who was playing any title right now.
        let alone = s.as_object_mut().and_then(|o| o.remove("group_seen_alone"));
        if !user.perms.see_everyone {
            match alone {
                Some(g) => s["group"] = g,
                None => _ = s.as_object_mut().and_then(|o| o.remove("group")),
            }
        }
    }
    if !user.perms.see_network {
        // Whether somebody plays from home says where they are, as their address does.
        for s in &mut sessions {
            s["remote_ip"] = Value::Null;
            s["is_local"] = Value::Null;
        }
    }
    json!({ "sessions": sessions })
}

/// How many streams [`now_playing_for`] shows one person: everybody's, or their own.
pub fn streams_of(app: &App, user_id: &str, see_everyone: bool) -> usize {
    app.live.read().unwrap().iter().filter(|s| see_everyone || s["user_id"].as_str() == Some(user_id)).count()
}

pub async fn now_playing(State(app): State<App>, user: AuthUser) -> ApiResult {
    Ok(Json(now_playing_for(&marked_live(&app).await, &user)))
}

pub async fn summary(State(app): State<App>, user: AuthUser) -> ApiResult {
    Ok(Json(summary_for(&app, &user).await?))
}

/// `/summary` as one person is answered it, by HTTP or by the live channel.
pub async fn summary_for(app: &App, user: &AuthUser) -> Result<Value> {
    let scope_user = (!user.perms.see_everyone).then(|| user.id.clone());
    let (plays, last_sync): (i64, Option<i64>) = app
        .db
        .call(move |c| {
            let plays = match &scope_user {
                Some(u) => c.query_row("SELECT COUNT(*) FROM visible_playbacks WHERE user_id = ?1", [u], |r| r.get(0))?,
                None => c.query_row("SELECT COUNT(*) FROM visible_playbacks", [], |r| r.get(0))?,
            };
            let last = c.query_row("SELECT MAX(updated_at) FROM items", [], |r| r.get::<_, Option<i64>>(0))?.filter(|t| *t > 0);
            Ok((plays, last))
        })
        .await?;
    let collector = app.collector.read().unwrap().clone();
    let active = if user.perms.see_everyone {
        collector.active_sessions
    } else {
        streams_of(app, &user.id, false)
    };
    Ok(json!({
        "active_sessions": active, "plays_total": plays, "last_sync_at": last_sync,
        "collector_ok": collector.connected, "collector_live": collector.socket_live, "version": env!("CARGO_PKG_VERSION"),
    }))
}

// ---------------------------------------------------------------- server log

#[derive(Deserialize, Default)]
pub struct EventsQuery {
    page: Option<i64>,
    per_page: Option<i64>,
    q: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    sort: Option<String>,
    dir: Option<String>,
}

const EVENT_SORTS: [(&str, &str); 4] =
    [("when", "e.date"), ("event", "e.name COLLATE NOCASE"), ("type", "e.type COLLATE NOCASE"), ("user", "u.name COLLATE NOCASE")];

pub async fn events(State(app): State<App>, ServerViewer(user): ServerViewer, Query(q): Query<EventsQuery>) -> ApiResult {
    let out = app.db.call(move |c| events_page(c, &q, &user.id, user.perms)).await?;
    Ok(Json(out))
}

/// The lines of the log about signing in: an authentication or a session starting. `events_page` takes their text to
/// name a person and an address, whatever their columns hold.
const SIGN_IN_EVENTS: &str = "e.type LIKE '%Authentication%' OR e.type = 'SessionStarted'";

/// Jellyfin's activity log names who did what and from which address. Somebody else's lines are see_everyone's and an
/// address is see_network's, here as on every other page; see_server opens the log itself.
fn events_page(c: &Connection, q: &EventsQuery, viewer: &str, perms: crate::auth::Perms) -> Result<Value> {
    let page = Page::of(q.page, q.per_page, 50, 200);
    let mut clauses: Vec<String> = vec![];
    let mut args: Vec<SqlValue> = vec![];
    if !perms.see_everyone {
        clauses.push(format!("(e.user_id = ? OR (e.user_id IS NULL AND NOT ({SIGN_IN_EVENTS})))"));
        args.push(viewer.to_string().into());
    }
    if let Some(t) = q.kind.as_ref().filter(|t| !t.is_empty()) {
        clauses.push("e.type = ?".into());
        args.push(t.clone().into());
    }
    // Where the text may carry an address, it is neither shown nor searched without see_network.
    let told = if perms.see_network { "1".to_string() } else { format!("(COALESCE(e.remote_ip, '') = '' AND NOT ({SIGN_IN_EVENTS}))") };
    for like in like_words(q.q.as_deref()) {
        clauses.push(format!("(e.name LIKE ? ESCAPE '\\' OR ({told} AND (e.short_overview LIKE ? ESCAPE '\\' OR e.overview LIKE ? ESCAPE '\\')))"));
        args.extend([like.clone().into(), like.clone().into(), like.into()]);
    }
    let wh = if clauses.is_empty() { String::new() } else { format!("WHERE {}", clauses.join(" AND ")) };
    let total: i64 = c.query_row(&format!("SELECT COUNT(*) FROM server_events e {wh}"), params_from_iter(args.iter()), |r| r.get(0))?;
    let rows = rows_json(
        c,
        &format!(
            "SELECT e.id, e.date, e.name, CASE WHEN {told} THEN COALESCE(e.overview, e.short_overview) END AS overview, e.type, e.severity,
                    e.user_id, u.name AS user_name, e.item_id
             FROM server_events e LEFT JOIN users u ON u.id = e.user_id {wh}
             ORDER BY {} LIMIT {} OFFSET {}",
            order_by(&EVENT_SORTS, q.sort.as_deref(), q.dir.as_deref(), "e.date DESC, e.id DESC"),
            page.limit(),
            page.offset()
        ),
        &args,
    )?;
    Ok(json!({ "total": total, "page": page.number(), "per_page": page.limit(), "rows": rows }))
}

// ---------------------------------------------------------------- v0.2: insights

fn external_links(item_type: Option<&str>, provider_ids: Option<Value>) -> Vec<Value> {
    let Some(Value::Object(ids)) = provider_ids else { return vec![] };
    let clean = |v: &Value| v.as_str().filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')).map(str::to_string);
    let tmdb_kind = if matches!(item_type, Some("Series" | "Season" | "Episode")) { "tv" } else { "movie" };
    let mut out = vec![];
    for (key, value) in &ids {
        let Some(id) = clean(value) else { continue };
        let link = match key.to_ascii_lowercase().as_str() {
            "imdb" => ("IMDb", format!("https://www.imdb.com/title/{id}/")),
            "tmdb" => ("TMDB", format!("https://www.themoviedb.org/{tmdb_kind}/{id}")),
            "tvdb" if tmdb_kind == "tv" => ("TVDB", format!("https://www.thetvdb.com/dereferrer/series/{id}")),
            "musicbrainzalbum" => ("MusicBrainz", format!("https://musicbrainz.org/release/{id}")),
            _ => continue,
        };
        out.push(json!({ "label": link.0, "url": link.1 }));
    }
    out
}

/// Which of a title's `json_each(…genres) g` count: text, and no more of them than any title honestly has. A list stored
/// before that was checked can be of any length.
pub(crate) const REAL_GENRE: &str = "g.type = 'text' AND g.key < 32";
/// Genres shown by name; the rest are one row.
const GENRES_SHOWN: i64 = 12;

/// Watch time per genre. Episodes carry no genres of their own, so they count towards their series'.
pub(crate) fn genre_buckets(conn: &Connection, cond: &Cond) -> Result<Vec<Value>> {
    // Counted per title first, then spread over each title's genres: looking a title and its genres up once per play
    // instead took twice as long (1.2 s on a million plays), for the same numbers.
    let sql = format!(
        "WITH genres AS (
            SELECT g.value AS name, SUM(t.plays) AS plays, SUM(t.watch_s) AS watch_s
            FROM (SELECT COALESCE(p.series_id, p.item_id) AS title, COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s
                  FROM visible_playbacks p {} GROUP BY 1) t
            JOIN items gi ON gi.id = t.title, json_each(gi.genres) g WHERE {REAL_GENRE} GROUP BY 1),
         ranked AS (SELECT *, MIN(ROW_NUMBER() OVER (ORDER BY plays DESC, watch_s DESC, name), {GENRES_SHOWN} + 1) AS place FROM genres)
         SELECT CASE WHEN place > {GENRES_SHOWN} THEN 'Other' ELSE MAX(name) END AS name, SUM(plays) AS plays, SUM(watch_s) AS watch_s
         FROM ranked GROUP BY place ORDER BY place",
        cond.sql()
    );
    let mut v: Vec<Value> = rows_json(conn, &sql, &cond.args)?.into_iter().map(Value::Object).collect();
    v.sort_by_key(|b| std::cmp::Reverse(b["watch_s"].as_i64().unwrap_or(0)));
    Ok(v)
}

fn jellyfin_flags(conn: &Connection, user_id: &str) -> Result<Value> {
    let row = one_json(
        conn,
        "SELECT COALESCE(SUM(ui.played AND i.type = 'Movie'), 0) AS played_movies,
                COALESCE(SUM(ui.played AND i.type = 'Episode'), 0) AS played_episodes,
                COALESCE(SUM(ui.is_favorite), 0) AS favorites, COUNT(*) AS n
         FROM user_items ui LEFT JOIN items i ON i.id = ui.item_id WHERE ui.user_id = ?1",
        &[user_id.to_string().into()],
    )?;
    Ok(match row {
        Some(mut r) if r.get("n").and_then(Value::as_i64).unwrap_or(0) > 0 => {
            r.remove("n");
            Value::Object(r)
        }
        _ => Value::Null,
    })
}

/// The local day of a moment, looked up once per quarter hour of UTC rather than once per moment: every UTC offset and
/// every daylight-saving change in use falls on a whole quarter hour, so a local date cannot change inside one. Asked
/// in order, as [`concurrency`] asks, a history needs as many lookups as quarter hours it spans, not as plays it holds.
pub(crate) struct LocalDays<'a> {
    lookup: Box<dyn FnMut(i64) -> Result<String> + 'a>,
    last: Option<(i64, String)>,
}

impl<'a> LocalDays<'a> {
    fn new(lookup: impl FnMut(i64) -> Result<String> + 'a) -> Self {
        Self { lookup: Box::new(lookup), last: None }
    }

    /// The buckets of moments as SQLite says them: a day's own, or for weeks the Monday of its week. (A month is asked
    /// for by nobody yet, and would be answered `YYYY-MM`.)
    pub(crate) fn for_bucket(conn: &'a Connection, bucket: Bucket) -> Result<Self> {
        let mut stmt = conn.prepare_cached(&bucket.moment_sql())?;
        Ok(Self::new(move |at| Ok(stmt.query_row([at], |r| r.get(0))?)))
    }

    pub(crate) fn of(&mut self, at: i64) -> Result<&str> {
        let quarter = at.div_euclid(900);
        if self.last.as_ref().map(|(q, _)| *q) != Some(quarter) {
            #[cfg(test)]
            DAYS_ASKED.with(|n| n.set(n.get() + 1));
            self.last = Some((quarter, (self.lookup)(quarter * 900)?));
        }
        Ok(self.last.as_ref().map(|(_, day)| day.as_str()).unwrap_or_default())
    }
}

#[cfg(test)]
thread_local! {
    /// How many local days were looked up on this thread, for the tests that hold a series to one a quarter hour.
    pub(crate) static DAYS_ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The ways of playing the peak is split by, as `play_method` spells them.
pub(crate) const METHODS: [&str; 3] = ["Transcode", "DirectStream", "DirectPlay"];

/// Sweep over play intervals: the most streams that ever overlapped, the most of each of `METHODS` (each its own
/// maximum, not the split at the peak), and the peak per bucket, with the most of each way of playing in it. A stream is in
/// every bucket it runs through, not only the one it began in.
fn concurrency(conn: &Connection, scope: &Scope, cond: &Cond) -> Result<Value> {
    // `play_method` may be NULL (a row restored from a backup written before the column existed has nothing to put
    // there), so it is read as an Option: compared in SQL, `NULL = 'Transcode'` was NULL, not a boolean, and made this
    // whole page a 500 for everybody until that one row was found. Such a play counts in the peak and in no split.
    // Tautulli's are left out, as Capacity leaves them out: a viewing resumed weeks later is one row from its first start to
    // its last stop, and would be a stream for all of them.
    let sql = format!("SELECT p.started_at, p.ended_at, p.play_method FROM visible_playbacks p {}", cond.with_raw(sweep::STREAM_SQL).sql());
    // Capacity's points, eight bytes each and sorted where they lie: all time is everybody's whole history on a request,
    // and wider points sorted through a copy were a gigabyte for ten million plays. The tag is which of `METHODS` it
    // played as, or `UNSAID`.
    const UNSAID: u8 = METHODS.len() as u8;
    const _: () = assert!(METHODS.len() < 4, "a point's tag is two bits");
    let mut points: Vec<u64> = vec![];
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(cond.args.iter()))?;
    while let Some(r) = rows.next()? {
        let (start, end, method): (i64, i64, Option<String>) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let method = method.and_then(|m| METHODS.iter().position(|x| *x == m)).map_or(UNSAID, |m| m as u8);
        points.extend([sweep::point(start, true, method), sweep::point(end, false, method)]);
    }
    // Ends sort before starts at the same instant, so back-to-back episodes are not "two streams".
    points.sort_unstable();

    let (series_template, bucket) = daily(conn, scope, cond)?;
    // The bucket's peak, and the most of each of `METHODS` at once in it.
    let mut per_bucket: std::collections::HashMap<String, (i32, [i32; METHODS.len()])> = Default::default();
    let (mut live, mut peak, mut peak_at) = (0, 0, None);
    let (mut live_by, mut peak_by) = ([0; METHODS.len()], [0; METHODS.len()]);
    let mut days = LocalDays::for_bucket(conn, bucket)?;
    let mut note = |date: &str, live: i32, live_by: [i32; METHODS.len()]| {
        if !per_bucket.contains_key(date) {
            per_bucket.insert(date.to_string(), Default::default());
        }
        let Some((peak, by)) = per_bucket.get_mut(date) else { return };
        *peak = (*peak).max(live);
        for (b, l) in by.iter_mut().zip(live_by) {
            *b = (*b).max(l);
        }
    };
    let first_day = series_template.first().and_then(|d| d["date"].as_str()).and_then(dates::day);
    let (step, now) = (bucket.step(), db::now());
    for (i, &point) in points.iter().enumerate() {
        let (at, delta, method) = sweep::read(point);
        live += delta;
        if method != UNSAID {
            let m = usize::from(method);
            live_by[m] += delta;
            peak_by[m] = peak_by[m].max(live_by[m]);
        }
        if live > peak {
            peak = live;
            peak_at = Some(at);
        }
        // What is live now stays so until the next point: in this bucket, and in every one that begins before then. A
        // play that says it ends after today ends today here, where the series does.
        let until = points.get(i + 1).map_or(at, |next| sweep::read(*next).0);
        if live == 0 || until == at {
            continue;
        }
        let from = days.of(at)?.to_string();
        note(&from, live, live_by);
        let to = days.of((until - 1).min(now.max(at)))?.to_string();
        if from != to && let (Some(from), Some(to)) = (dates::day(&from), dates::day(&to)) {
            let mut on = first_day.map_or(from + step, |f| f.max(from + step));
            while on <= to {
                note(&on.to_string(), live, live_by);
                on += step;
            }
        }
    }
    let series: Vec<Value> = series_template
        .iter()
        .map(|d| {
            let date = d["date"].as_str().unwrap_or_default();
            let (peak, by) = per_bucket.get(date).copied().unwrap_or_default();
            let by: Map<String, Value> = METHODS.iter().zip(by).map(|(m, n)| (m.to_string(), json!(n))).collect();
            json!({ "date": date, "peak": peak, "by": by })
        })
        .collect();
    let [peak_transcodes, peak_direct_streams, peak_direct_plays] = peak_by;
    Ok(json!({ "peak": peak, "peak_at": peak_at, "peak_transcodes": peak_transcodes, "peak_direct_streams": peak_direct_streams,
               "peak_direct_plays": peak_direct_plays, "series": series, "bucket": bucket }))
}

/// A caller's scope, resolved once, for a handler that runs its queries side by side.
async fn resolved(app: &App, user: &AuthUser, q: &FilterQuery) -> Result<Scope> {
    let scope = Scope::new(app, user, q);
    app.db.call(move |c| scope.resolve(c)).await
}

/// One part of a page on a pooled connection of its own, so that parts which need nothing from each other run side by
/// side: each is one core's work in SQLite, and one after another a page takes the sum of them.
async fn apart<T, F>(app: App, scope: Scope, f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(&Connection, &Scope) -> Result<T> + Send + 'static,
{
    app.db.call(move |c| f(c, &scope)).await
}

fn insight_network(c: &Connection, scope: &Scope) -> Result<Vec<Value>> {
    if !scope.perms.see_network {
        return Ok(vec![]);
    }
    buckets(c, &scope.cond(), "CASE p.is_local WHEN 1 THEN 'Local' WHEN 0 THEN 'Remote' ELSE 'Unknown' END", "", 3)
}

/// What actually went over the wire: the transcoded bitrate when transcoding, else the file's.
fn insight_data_bytes(c: &Connection, scope: &Scope) -> Result<i64> {
    let cond = scope.cond();
    Ok(c.query_row(
        &format!(
            "SELECT CAST(COALESCE(SUM(COALESCE(json_extract(p.transcode, '$.bitrate'), p.bitrate) / 8.0 * p.duration_s), 0) AS INTEGER)
             FROM visible_playbacks p {}",
            cond.sql()
        ),
        params_from_iter(cond.args.iter()),
        |r| r.get(0),
    )?)
}

fn insight_client_methods(c: &Connection, scope: &Scope) -> Result<Vec<Map<String, Value>>> {
    let cm = scope.cond().with_raw("p.client IS NOT NULL");
    rows_json(
        c,
        &format!(
            "SELECT p.client, COALESCE(SUM(p.play_method = 'DirectPlay'), 0) AS direct_play, COALESCE(SUM(p.play_method = 'DirectStream'), 0) AS direct_stream,
                    COALESCE(SUM(p.play_method = 'Transcode'), 0) AS transcode, COALESCE(SUM(p.duration_s), 0) AS watch_s
             FROM visible_playbacks p {} GROUP BY p.client ORDER BY COUNT(*) DESC LIMIT 12",
            cm.sql()
        ),
        &cm.args,
    )
}

/// How far plays of films and episodes got, in four bands named in the caller's language, which the database's thread
/// this runs on is handed (`Db::call`).
fn insight_completion(c: &Connection, scope: &Scope) -> Result<Vec<Value>> {
    let video = scope.cond().with_raw("p.item_type IN ('Movie', 'Episode') AND COALESCE(p.runtime_s, 0) > 0");
    let comp = one_json(
        c,
        &format!(
            "WITH r AS (SELECT MIN(1.0, {STOP_S} * 1.0 / p.runtime_s) AS f FROM visible_playbacks p {})
             SELECT COALESCE(SUM(f < 0.1), 0) AS a, COALESCE(SUM(f >= 0.1 AND f < 0.5), 0) AS b,
                    COALESCE(SUM(f >= 0.5 AND f < 0.9), 0) AS c, COALESCE(SUM(f >= 0.9), 0) AS d FROM r",
            video.sql()
        ),
        &video.args,
    )?
    .unwrap_or_default();
    Ok([("under_10", "a"), ("from_10_to_50", "b"), ("from_50_to_90", "c"), ("finished", "d")]
        .iter()
        .map(|(band, k)| json!({ "name": crate::i18n::t(&format!("server.stats.completion.{band}"), &[]), "plays": comp.get(*k).cloned().unwrap_or(json!(0)) }))
        .collect())
}

fn insight_behaviour(c: &Connection, scope: &Scope) -> Result<Option<Map<String, Value>>> {
    let live = scope.cond().with_raw("p.source = 'live' AND p.active = 0");
    one_json(
        c,
        &format!(
            "SELECT COUNT(*) AS plays_measured, ROUND(COALESCE(AVG(p.pause_count), 0), 2) AS avg_pauses,
                    ROUND(COALESCE(AVG(p.seek_count), 0), 2) AS avg_seeks,
                    ROUND(COALESCE(AVG(COALESCE(p.start_position_s, 0) > 30), 0), 3) AS resumed_share
             FROM visible_playbacks p {}",
            live.sql()
        ),
        &live.args,
    )
}

fn insight_failed_logins(c: &Connection, scope: &Scope) -> Result<Vec<Map<String, Value>>> {
    // Whoever was tried is somebody else (`notify::wanted_by`'s rule for failed sign-ins), and where from is see_network's.
    if !(scope.perms.see_server && scope.perms.see_everyone) {
        return Ok(vec![]);
    }
    let said = if scope.perms.see_network { "COALESCE(' · ' || COALESCE(e.short_overview, e.overview), '')" } else { "''" };
    let mut args: Vec<SqlValue> = vec![];
    let mut wh = "WHERE (e.type LIKE '%AuthenticationFail%' OR e.name LIKE '%failed%login%' OR e.name LIKE '%Failed login%')".to_string();
    if let Some(s) = scope.since {
        wh.push_str(" AND e.date >= ?");
        args.push(s.into());
    }
    if let Some(u) = scope.until {
        wh.push_str(" AND e.date < ?");
        args.push(u.into());
    }
    rows_json(
        c,
        &format!(
            "SELECT e.date, e.name || {said} AS overview, u.name AS user_name
             FROM server_events e LEFT JOIN users u ON u.id = e.user_id {wh} ORDER BY e.date DESC LIMIT 10"
        ),
        &args,
    )
}

// ---------------------------------------------------------------- a breakdown: plays by one thing, split by another

/// The words a breakdown's `by` may be, as `SplitBy::asked` reads them, for whatever offers them to a client.
pub(crate) const SPLIT_BY: [&str; 2] = ["type", "method"];

/// What each row of a breakdown is split by: the kind of media, or how it was played.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SplitBy {
    Type,
    Method,
}

impl SplitBy {
    fn asked(v: Option<&str>) -> SplitBy {
        if v == Some("method") { SplitBy::Method } else { SplitBy::Type }
    }
    fn sql(self) -> String {
        match self {
            SplitBy::Type => type_group_sql(),
            // A play that never said how it played (restored from before the column) counts in its row and in no part.
            SplitBy::Method => "p.play_method".to_string(),
        }
    }
    fn keys(self) -> &'static [&'static str] {
        match self {
            SplitBy::Type => &TYPE_GROUPS,
            SplitBy::Method => &["DirectPlay", "DirectStream", "Transcode"],
        }
    }
    /// Every part, `[plays, watch_s]`, in `keys` order and zero where nothing was found.
    fn parts(self, found: &Parts) -> Value {
        let mut m = Map::new();
        for k in self.keys() {
            let (n, w) = found.get(*k).copied().unwrap_or_default();
            m.insert(k.to_string(), json!([n, w]));
        }
        Value::Object(m)
    }
}

/// What the rows of a breakdown are: ranked things (apps, people, resolutions) or a run of days or months.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Group {
    Client,
    User,
    SourceResolution,
    StreamResolution,
    Day,
    Month,
}

impl Group {
    pub(crate) fn asked(v: &str) -> Option<Group> {
        Some(match v {
            "client" => Group::Client,
            "user" => Group::User,
            "source_resolution" => Group::SourceResolution,
            "stream_resolution" => Group::StreamResolution,
            "day" => Group::Day,
            "month" => Group::Month,
            _ => return None,
        })
    }
}

/// The size (`width` or `height`) a play was sent at: a transcode that changed the picture says its own, anything else
/// sends the file's.
fn sent_size(d: &str) -> String {
    format!(
        "(CASE WHEN p.play_method = 'Transcode' AND json_extract(p.transcode, '$.is_video_direct') = 0 AND json_extract(p.transcode, '$.{d}') IS NOT NULL
               THEN json_extract(p.transcode, '$.{d}') ELSE p.{d} END)"
    )
}

/// The rows of a ranked split: `key`, `name`, the part `g`, plays and seconds, one row per key and part.
fn split_sql(group: Group, by: SplitBy, cond: &str) -> String {
    // (what is grouped on, what it is called, what is joined to name it)
    let (key, name, join) = match group {
        Group::User => ("p.user_id", "COALESCE(u.name, MAX(p.user_name))", "LEFT JOIN users u ON u.id = p.user_id"),
        Group::SourceResolution | Group::StreamResolution => {
            // The plays are counted by size first, and each size there is is classed once.
            let (w, h) = if group == Group::StreamResolution { (sent_size("width"), sent_size("height")) } else { ("p.width".into(), "p.height".into()) };
            let class = RESOLUTION_SQL.replace("p.", "r.");
            return format!(
                "SELECT {class} AS key, {class} AS name, r.g, SUM(r.n), SUM(r.secs)
                 FROM (SELECT {w} AS width, {h} AS height, {} AS g, COUNT(*) AS n, COALESCE(SUM(p.duration_s), 0) AS secs
                       FROM visible_playbacks p {cond} GROUP BY 1, 2, 3) r
                 GROUP BY key, r.g",
                by.sql()
            );
        }
        _ => ("p.client", "p.client", ""),
    };
    format!("SELECT {key} AS key, {name} AS name, {} AS g, COUNT(*), COALESCE(SUM(p.duration_s), 0) FROM visible_playbacks p {join} {cond} GROUP BY key, g", by.sql())
}

/// Rows gathered by key, in the order the keys were first met. A key's row is found with one look-up, never by
/// searching everything gathered so far: by person, a server of tens of thousands of accounts made that quadratic,
/// seconds of a pooled connection held for one chart.
struct Gathered<K, R> {
    rows: Vec<(K, R)>,
    at: std::collections::HashMap<K, usize>,
}

impl<K, R> Default for Gathered<K, R> {
    fn default() -> Self {
        Gathered { rows: vec![], at: Default::default() }
    }
}

impl<K: Clone + Eq + std::hash::Hash, R> Gathered<K, R> {
    /// The key's row, which `new` makes when this is the first of it.
    fn row(&mut self, key: &K, new: impl FnOnce() -> R) -> &mut R {
        let i = match self.at.get(key) {
            Some(&i) => i,
            None => {
                self.at.insert(key.clone(), self.rows.len());
                self.rows.push((key.clone(), new()));
                self.rows.len() - 1
            }
        };
        &mut self.rows[i].1
    }
}

/// Plays grouped by one thing and split by another: ranked rows (`rank`, at most `limit`) of `{id, name, plays, watch_s,
/// by}`, or a gap-free series of `{date, …}`. Each part of `by` is `[plays, watch_s]`.
pub(crate) fn breakdown(conn: &Connection, scope: &Scope, group: Group, by: SplitBy, rank: Rank, limit: usize) -> Result<Value> {
    let cond = scope.cond();
    if matches!(group, Group::Day | Group::Month) {
        let (rows, bucket) = periods(conn, scope, &cond, by, group == Group::Month)?;
        return Ok(json!({ "keys": by.keys(), "bucket": bucket, "rows": rows }));
    }
    let sql = split_sql(group, by, &cond.sql());
    struct Row {
        name: String,
        plays: i64,
        watch: i64,
        parts: Parts,
    }
    let mut gathered: Gathered<String, Row> = Gathered::default();
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(cond.args.iter()))?;
    while let Some(r) = rows.next()? {
        let (key, name, part, n, w): (Option<String>, Option<String>, Option<String>, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
        let Some(key) = key else { continue };
        let row = gathered.row(&key, || Row { name: name.unwrap_or_else(|| key.clone()), plays: 0, watch: 0, parts: Default::default() });
        (row.plays, row.watch) = (row.plays + n, row.watch + w);
        if let Some(part) = part {
            let e = row.parts.entry(part).or_default();
            *e = (e.0 + n, e.1 + w);
        }
    }
    let mut found = gathered.rows;
    // Most first, and rows that tie by name whatever its case: lowered once a row, where lowering both names at every
    // comparison of a tie was two allocations each, on a server where every person ties.
    found.sort_by_cached_key(|(_, r)| (std::cmp::Reverse(if rank == Rank::Watch { (r.watch, r.plays) } else { (r.plays, r.watch) }), r.name.to_lowercase()));
    let rows: Vec<Value> = found
        .into_iter()
        .take(limit)
        .map(|(key, r)| {
            let id = if group == Group::User { json!(key) } else { Value::Null };
            json!({ "id": id, "name": r.name, "plays": r.plays, "watch_s": r.watch, "by": by.parts(&r.parts) })
        })
        .collect();
    Ok(json!({ "keys": by.keys(), "bucket": Value::Null, "rows": rows }))
}

#[derive(Deserialize)]
pub struct SplitQuery {
    // Not `#[serde(flatten)]`: flattening makes serde_urlencoded hand numbers over as strings.
    days: Option<i64>,
    from: Option<Day>,
    to: Option<Day>,
    user_id: Option<String>,
    library_id: Option<String>,
    group: Option<String>,
    by: Option<String>,
    sort: Option<String>,
    limit: Option<i64>,
}

pub async fn split(State(app): State<App>, user: AuthUser, Query(q): Query<SplitQuery>) -> ApiResult {
    let group = q.group.as_deref().and_then(Group::asked).ok_or_else(|| ApiError::bad_request(crate::i18n::t("server.stats.unknown_group", &[])))?;
    let by = SplitBy::asked(q.by.as_deref());
    let rank = if q.sort.as_deref() == Some("watch") { Rank::Watch } else { Rank::Plays };
    let limit = q.limit.unwrap_or(10).clamp(1, 50) as usize;
    let filter = FilterQuery { days: q.days, from: q.from, to: q.to, user_id: q.user_id, library_id: q.library_id };
    Ok(Json(scoped(&app, &user, &filter, move |c, s| breakdown(c, s, group, by, rank, limit)).await?))
}

// ---------------------------------------------------------------- a profile's four figures

/// The spans a profile shows: today, the last 7 and 30 days, and all time.
const SPANS: [i64; 4] = [1, 7, 30, 0];

/// Plays and time watched over every one of `SPANS`, for whoever and wherever `scope` names, in one pass: a page that
/// fetched a whole list per span to find one row in it read every person's or library's plays four times.
pub(crate) fn spans(conn: &Connection, scope: &Scope) -> Result<Vec<Value>> {
    let whole = scope.all_time();
    let cond = whole.cond();
    let mut parts = vec![];
    for days in SPANS {
        // Each span starts where the pages' own `days` would: local midnight `days - 1` days ago.
        let since = Scope { days, ..whole.clone() }.resolve(conn)?.since;
        let within = since.map_or("1".to_string(), |s| format!("p.started_at >= {s}"));
        parts.push(format!("COALESCE(SUM({within}), 0), COALESCE(SUM(CASE WHEN {within} THEN p.duration_s END), 0)"));
    }
    let sql = format!("SELECT {} FROM visible_playbacks p {}", parts.join(", "), cond.sql());
    let row: Vec<i64> = conn.query_row(&sql, params_from_iter(cond.args.iter()), |r| (0..SPANS.len() * 2).map(|i| r.get(i)).collect())?;
    Ok(SPANS.iter().enumerate().map(|(i, d)| json!({ "days": d, "plays": row[2 * i], "watch_s": row[2 * i + 1] })).collect())
}

/// `/api/stats/spans`: the four figures and whose or which they are (the person's row as `/api/users` gives it, or the
/// library's as `/api/libraries` does), so a profile is one request.
fn spans_answer(conn: &Connection, scope: &Scope) -> Result<Value> {
    let whole = scope.all_time();
    let user = match scope.user_ids.as_slice() {
        [one] => user_rows(conn, &Scope { user_ids: vec![], ..whole.clone() }, Some(one))?.into_iter().next(),
        _ => None,
    };
    let library = match &scope.library_id {
        Some(l) => library_rows(conn, &whole, Some(l))?.into_iter().next(),
        None => None,
    };
    Ok(json!({ "user": user, "library": library, "spans": spans(conn, scope)? }))
}

pub async fn spans_handler(State(app): State<App>, user: AuthUser, Query(q): Query<FilterQuery>) -> ApiResult {
    Ok(Json(scoped(&app, &user, &FilterQuery { days: None, from: None, to: None, ..q }, spans_answer).await?))
}

/// Every part of `/api/stats/insights`, in the order they are answered.
const INSIGHTS: [&str; 8] = ["concurrency", "network", "data_bytes", "genres", "client_methods", "completion", "behaviour", "failed_logins"];

/// The parts a caller asked for with `parts=` (comma-separated), in `INSIGHTS` order; none known, or none named, is all.
fn insight_parts(asked: Option<&str>) -> Vec<&'static str> {
    let named: Vec<&str> = asked.unwrap_or_default().split(',').map(str::trim).collect();
    let picked: Vec<&'static str> = INSIGHTS.iter().copied().filter(|p| named.contains(p)).collect();
    if picked.is_empty() { INSIGHTS.to_vec() } else { picked }
}

#[derive(Deserialize)]
pub struct InsightsQuery {
    // Not `#[serde(flatten)]`: flattening makes serde_urlencoded hand numbers over as strings.
    days: Option<i64>,
    from: Option<Day>,
    to: Option<Day>,
    user_id: Option<String>,
    library_id: Option<String>,
    parts: Option<String>,
}

/// A part's work, run only when one of the parts it answers was asked for.
async fn when<T>(wanted: bool, work: impl std::future::Future<Output = Result<T>>) -> Result<Option<T>> {
    Ok(if wanted { Some(work.await?) } else { None })
}

pub async fn insights(State(app): State<App>, user: AuthUser, Query(q): Query<InsightsQuery>) -> ApiResult {
    // Passes over the history that need nothing from each other, in five groups of about equal cost, each on a
    // connection of its own (one of the pool's six stays free for the collector). One after another they took the sum
    // of their times, 4.1 s on a million plays. A group runs only for a part asked for (`parts=`).
    let parts = insight_parts(q.parts.as_deref());
    let wants = |names: &[&str]| names.iter().any(|n| parts.contains(n));
    let filter = FilterQuery { days: q.days, from: q.from, to: q.to, user_id: q.user_id, library_id: q.library_id };
    let scope = resolved(&app, &user, &filter).await?;
    let (concurrency, genres, client_methods, people, sent) = tokio::try_join!(
        when(wants(&["concurrency"]), apart(app.clone(), scope.clone(), |c, s| concurrency(c, s, &s.cond()))),
        when(wants(&["genres"]), apart(app.clone(), scope.clone(), |c, s| genre_buckets(c, &s.cond()))),
        when(wants(&["client_methods"]), apart(app.clone(), scope.clone(), insight_client_methods)),
        when(wants(&["network", "completion", "behaviour"]), apart(app.clone(), scope.clone(), |c, s| Ok((insight_network(c, s)?, insight_completion(c, s)?, insight_behaviour(c, s)?)))),
        when(wants(&["data_bytes", "failed_logins"]), apart(app.clone(), scope.clone(), |c, s| Ok((insight_data_bytes(c, s)?, insight_failed_logins(c, s)?)))),
    )?;
    let (network, completion, behaviour) = people.map_or((None, None, None), |(n, c, b)| (Some(n), Some(c), Some(b)));
    let (data_bytes, failed_logins) = sent.map_or((None, None), |(d, f)| (Some(d), Some(f)));
    let all = [
        ("concurrency", concurrency.map(|v| json!(v))), ("network", network.map(|v| json!(v))), ("data_bytes", data_bytes.map(|v| json!(v))),
        ("genres", genres.map(|v| json!(v))), ("client_methods", client_methods.map(|v| json!(v))), ("completion", completion.map(|v| json!(v))),
        ("behaviour", behaviour.map(|v| json!(v))), ("failed_logins", failed_logins.map(|v| json!(v))),
    ];
    let out: Map<String, Value> = all.into_iter().filter(|(k, _)| parts.contains(k)).filter_map(|(k, v)| v.map(|v| (k.to_string(), v))).collect();
    Ok(Json(Value::Object(out)))
}

// ---------------------------------------------------------------- v0.2: what the library is made of

#[derive(Deserialize)]
pub struct LibraryInsightsQuery {
    library_id: Option<String>,
}

fn lib_buckets(conn: &Connection, expr: &str, from: &str, wh: &str, args: &[SqlValue], order: &str, max: usize) -> Result<Vec<Value>> {
    let sql = format!(
        "SELECT {expr} AS name, COUNT(*) AS count, CAST(TOTAL(i.size_bytes) AS INTEGER) AS size_bytes
         FROM items i {from} {wh} GROUP BY 1 HAVING name IS NOT NULL ORDER BY {order}"
    );
    let rows = rows_json(conn, &sql, args)?;
    let mut out: Vec<Value> = vec![];
    let (mut n, mut sz) = (0i64, 0i64);
    for (i, r) in rows.into_iter().enumerate() {
        if i < max {
            out.push(Value::Object(r));
        } else {
            n += r["count"].as_i64().unwrap_or(0);
            sz = sz.saturating_add(r["size_bytes"].as_i64().unwrap_or(0));
        }
    }
    if n > 0 {
        out.push(json!({ "name": "Other", "count": n, "size_bytes": sz }));
    }
    Ok(out)
}

/// The libraries `library_id=a,b` names, as stored ids; none named is all of them.
fn make_up_libraries(asked: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for id in many(asked).iter().map(|s| crate::ids::asked(s)).filter(|s| !s.is_empty()) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

pub async fn library_insights(State(app): State<App>, user: AuthUser, Query(q): Query<LibraryInsightsQuery>) -> ApiResult {
    let libraries = make_up_libraries(q.library_id.as_deref());
    // Whose viewing "never watched" is about: everybody's with see_everyone, else the reader's own.
    let viewer = (!user.perms.see_everyone).then(|| user.id.clone());
    Ok(Json(app.db.call(move |c| library_make_up(c, &libraries, viewer.as_deref(), &crate::access::Access::for_user(c, &user)?)).await?))
}

/// What the files of the given libraries are made of (all of them when none is named), of what `access` may see. "Never
/// watched" is by `viewer` alone when one is named, by anybody otherwise.
fn library_make_up(c: &Connection, libraries: &[String], viewer: Option<&str>, access: &crate::access::Access) -> Result<Value> {
    // `AND <alias>.library_id IN (?, …) AND <what may be seen>`: every query below takes the same arguments.
    let in_libraries = |alias: &str| {
        let named = if libraries.is_empty() {
            String::new()
        } else {
            format!("AND {alias}.library_id IN ({})", std::iter::repeat_n("?", libraries.len()).collect::<Vec<_>>().join(", "))
        };
        format!("{named} AND {}", access.items_sql(alias).0)
    };
    let mut args: Vec<SqlValue> = libraries.iter().map(|l| l.clone().into()).collect();
    args.extend(access.items_sql("i").1);
    let lib_sql = in_libraries("i");
    let files = format!("WHERE i.removed = 0 AND i.size_bytes IS NOT NULL {lib_sql}");
    let video = format!("{files} AND i.video_codec IS NOT NULL");
    let titles = format!("WHERE i.removed = 0 AND i.type IN ('Movie', 'Series') {lib_sql}");
    let by_count = "count DESC, size_bytes DESC";
    let res_sql = RESOLUTION_SQL.replace("p.", "i.");

    let totals = one_json(
        c,
        &format!(
            "SELECT COALESCE(SUM(i.size_bytes IS NOT NULL), 0) AS files, CAST(TOTAL(i.size_bytes) AS INTEGER) AS size_bytes,
                    COALESCE(SUM(CASE WHEN i.size_bytes IS NOT NULL THEN i.runtime_s END), 0) AS runtime_s,
                    COALESCE(SUM(i.type = 'Movie'), 0) AS movies, COALESCE(SUM(i.type = 'Series'), 0) AS series,
                    COALESCE(SUM(i.type = 'Episode'), 0) AS episodes, COALESCE(SUM(i.type = 'Audio'), 0) AS tracks
             FROM items i WHERE i.removed = 0 {lib_sql}"
        ),
        &args,
    )?;

    // Month buckets for the last two years, gap-free.
    let added_rows = rows_json(
        c,
        &format!(
            "SELECT strftime('%Y-%m', i.date_created, 'unixepoch', 'localtime') AS month, COUNT(*) AS count
             FROM items i WHERE i.removed = 0 AND i.type IN ('Movie', 'Episode', 'Audio', 'Video', 'MusicVideo')
               AND i.date_created >= CAST(strftime('%s', 'now', 'localtime', 'start of month', '-23 months', 'utc') AS INTEGER) {lib_sql} GROUP BY 1"
        ),
        &args,
    )?;
    let found: std::collections::HashMap<String, i64> =
        added_rows.iter().filter_map(|r| Some((r["month"].as_str()?.to_string(), r["count"].as_i64()?))).collect();
    let today: String = c.query_row("SELECT date('now', 'localtime', 'start of month')", [], |r| r.get(0))?;
    let mut cursor = dates::day(&today).context("today")?;
    let mut added = vec![];
    for _ in 0..24 {
        let key = dates::month_key(cursor);
        added.push(json!({ "month": key, "count": found.get(&key).copied().unwrap_or(0) }));
        cursor = cursor.saturating_sub(1.month());
    }
    added.reverse();

    // A series weighs what its episodes weigh, of those that may be seen.
    let (seen, mut sized_args) = access.items_sql("e");
    sized_args.extend(args.iter().cloned());
    let sized = format!(
        "SELECT t.id, t.name, t.type, t.production_year AS year, t.date_created, t.id AS image_item_id,
                COALESCE(t.size_bytes, (SELECT CAST(TOTAL(e.size_bytes) AS INTEGER) FROM items e WHERE e.series_id = t.id AND e.removed = 0 AND {seen}), 0) AS size_bytes
         FROM items t WHERE t.removed = 0 AND t.type IN ('Movie', 'Series') {}",
        in_libraries("t")
    );
    let largest = rows_json(c, &format!("{sized} ORDER BY size_bytes DESC LIMIT 15"), &sized_args)?;
    // Nobody has played it here, and nobody has it marked as played in Jellyfin either.
    let whose = if viewer.is_some() { ("AND p.user_id = ?", "AND ui.user_id = ?") } else { ("", "") };
    let never = format!("NOT EXISTS (SELECT 1 FROM visible_playbacks p WHERE (p.item_id = t.id OR p.series_id = t.id) {})
         AND NOT EXISTS (SELECT 1 FROM user_items ui WHERE ui.played = 1 {} AND (ui.item_id = t.id OR ui.item_id IN (SELECT id FROM items WHERE series_id = t.id)))", whose.0, whose.1);
    let mut never_args = sized_args;
    never_args.extend(viewer.into_iter().flat_map(|v| [SqlValue::from(v.to_string()), SqlValue::from(v.to_string())]));
    let unwatched_items = rows_json(c, &format!("{sized} AND {never} ORDER BY size_bytes DESC LIMIT 25"), &never_args)?;
    let unwatched_totals =
        one_json(c, &format!("SELECT COUNT(*) AS count, CAST(TOTAL(size_bytes) AS INTEGER) AS size_bytes FROM ({sized} AND {never})"), &never_args)?.unwrap_or_default();

    Ok(json!({
        "totals": totals,
        "resolutions": lib_buckets(c, &res_sql, "", &video, &args, by_count, 12)?,
        "video_codecs": lib_buckets(c, "UPPER(i.video_codec)", "", &video, &args, by_count, 12)?,
        "video_ranges": lib_buckets(c, "i.video_range", "", &video, &args, by_count, 12)?,
        "containers": lib_buckets(c, "LOWER(i.container)", "", &files, &args, by_count, 12)?,
        "audio_codecs": lib_buckets(c, "UPPER(i.audio_codec)", "", &files, &args, by_count, 12)?,
        "audio_languages": lib_buckets(c, "al.value", ", json_each(i.audio_languages) al", &video, &args, by_count, 12)?,
        "subtitle_languages": lib_buckets(c, "sl.value", ", json_each(i.subtitle_languages) sl", &video, &args, by_count, 12)?,
        // A series row has no size of its own, so a per-genre size would only count the films.
        "genres": lib_buckets(c, "g.value", ", json_each(i.genres) g", &format!("{titles} AND {REAL_GENRE}"), &args, by_count, 12)?
            .into_iter()
            .map(|mut g| {
                g["size_bytes"] = json!(0);
                g
            })
            .collect::<Vec<_>>(),
        "decades": lib_buckets(c, "(i.production_year / 10 * 10) || 's'", "", &format!("{titles} AND i.production_year > 1800"), &args, "name", 30)?,
        "added": added, "largest": largest,
        "unwatched": { "count": unwatched_totals.get("count"), "size_bytes": unwatched_totals.get("size_bytes"), "items": unwatched_items },
    }))
}

// ---------------------------------------------------------------- v0.2: the Jellyfin server

pub async fn server(State(app): State<App>, ServerViewer(user): ServerViewer) -> ApiResult {
    let out = app
        .db
        .call(move |c| {
            let mut snapshot: Value = db::get_setting(c, "server_info")?.and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_else(|| {
                json!({ "fetched_at": null, "info": null, "storage": [], "plugins": [], "scheduled_tasks": [] })
            });
            snapshot["devices"] = json!(server_devices(c, &user.id, user.perms)?);
            Ok(snapshot)
        })
        .await?;
    Ok(Json(out))
}

/// A title the library no longer has, described from its plays: only `whose` when given, since a page about a title
/// somebody else played says that they did.
fn removed_title(c: &Connection, id: &str, whose: Option<&str>) -> Result<Option<Map<String, Value>>> {
    one_json(
        c,
        "SELECT ?1 AS id, name, type, 1 AS removed, 0 AS has_backdrop FROM (
            SELECT item_name AS name, item_type AS type, ended_at FROM visible_playbacks WHERE item_id = ?1 AND (?2 IS NULL OR user_id = ?2)
            UNION ALL
            SELECT series_name, 'Series', ended_at FROM visible_playbacks WHERE series_id = ?1 AND (?2 IS NULL OR user_id = ?2)
         ) ORDER BY ended_at DESC LIMIT 1",
        &[id.to_string().into(), whose.map(str::to_string).into()],
    )
}

/// A device id is see_network's, here as in every play; who used it last, and when, is see_everyone's unless it was the reader.
fn server_devices(c: &Connection, viewer: &str, perms: crate::auth::Perms) -> Result<Vec<Map<String, Value>>> {
    rows_json(
        c,
        "SELECT CASE WHEN ?1 THEN d.device_id END AS device_id, d.device_name AS name, d.client AS app, d.app_version,
                CASE WHEN ?2 OR d.user_id = ?3 THEN d.user_id END AS last_user_id,
                CASE WHEN ?2 OR d.user_id = ?3 THEN COALESCE(u.name, d.last_user_name) END AS last_user_name,
                CASE WHEN ?2 OR d.user_id = ?3 THEN d.last_seen END AS last_seen
         FROM devices d LEFT JOIN users u ON u.id = d.user_id ORDER BY d.last_seen DESC LIMIT 500",
        &[perms.see_network.into(), perms.see_everyone.into(), viewer.to_string().into()],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page from the address is held to what a list gives before it becomes a `LIMIT` and an `OFFSET`: multiplied out
    /// as it came, a large page number overflowed (a panic in a debug build, and in a release build a negative offset
    /// SQLite reads as the first page), and each list had its own copy of the arithmetic.
    #[test]
    fn a_page_is_held_to_what_a_list_gives_before_it_is_multiplied_out() {
        let page = |page, per_page| {
            let p = Page::of(page, per_page, 50, 200);
            (p.number(), p.limit(), p.offset())
        };
        assert_eq!(page(None, None), (1, 50, 0), "nothing asked for: the first page, at the list's own size");
        assert_eq!(page(Some(3), Some(25)), (3, 25, 50));
        assert_eq!(page(Some(0), Some(0)), (1, 1, 0));
        assert_eq!(page(Some(-7), Some(-7)), (1, 1, 0));
        assert_eq!(page(Some(2), Some(201)), (2, 200, 200), "no more than the list gives at once");
        assert_eq!(page(Some(i64::MAX), Some(i64::MAX)), (100_000, 200, 99_999 * 200), "far past the end, never the first page again");
        let fixed = Page::sized(i64::MAX, 60);
        assert_eq!((fixed.number(), fixed.limit(), fixed.offset()), (100_000, 60, 99_999 * 60));
    }

    /// A link into Jellyfin is made at the address an administrator gave for people to open it at. The one FinStats reads
    /// Jellyfin at is often inside the house, and only administrators are told that one.
    #[test]
    fn a_link_into_jellyfin_uses_its_inside_address_only_for_an_administrator() {
        let inside = Some("http://192.168.1.10:8096".to_string());
        assert_eq!(link_base(" https://jf.example.com ", inside.clone(), false).as_deref(), Some("https://jf.example.com"));
        assert_eq!(link_base("", inside.clone(), true).as_deref(), Some("http://192.168.1.10:8096"));
        assert_eq!(link_base("", inside, false), None);
    }

    fn conn() -> Connection {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
               ('live',         'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 100, 700, 600),
               ('jellystat',    'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 900, 1500, 600),
               ('streamystats', 'u2', 'bob',   'i1', 'Big Buck Bunny', 'Movie', 2000, 2600, 600);",
        )
        .unwrap();
        c
    }

    fn server_log() -> Connection {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO server_events(id, date, name, overview, short_overview, type, severity, user_id, item_id, remote_ip) VALUES
               (1, 100, 'alice is playing Big Buck Bunny', NULL, NULL, 'VideoPlayback', 'Information', 'u1', NULL, ''),
               (2, 200, 'bob is playing Sintel', NULL, NULL, 'VideoPlayback', 'Information', 'u2', NULL, ''),
               (3, 300, 'Plugin installed', NULL, NULL, 'PluginInstalled', 'Information', NULL, NULL, ''),
               (4, 400, 'Failed login try from carol', NULL, 'IP address: 203.0.113.7', 'AuthenticationFailed', 'Error', NULL, NULL, '203.0.113.7'),
               (5, 500, 'alice signed in', NULL, 'IP address: 203.0.113.9', 'AuthenticationSucceeded', 'Information', 'u1', NULL, '203.0.113.9');",
        )
        .unwrap();
        c
    }

    fn log_as(c: &Connection, q: &str, perms: crate::auth::Perms) -> Vec<(i64, Option<String>)> {
        let q = EventsQuery { q: Some(q.into()).filter(|s: &String| !s.is_empty()), ..Default::default() };
        events_page(c, &q, "u1", perms).unwrap()["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r["id"].as_i64().unwrap(), r["overview"].as_str().map(str::to_string)))
            .collect()
    }

    /// The server log is see_server's, but somebody else's activity in it is see_everyone's and an address is see_network's,
    /// as everywhere else: before, see_server alone read every sign-in address there was.
    #[test]
    fn the_server_log_keeps_other_people_and_addresses_to_their_own_permissions() {
        use crate::auth::Perms;
        let c = server_log();
        let server = Perms { see_server: true, ..Default::default() };
        assert_eq!(log_as(&c, "", server), vec![(5, None), (3, None), (1, None)], "the caller's own and the server's, no address");
        assert!(log_as(&c, "203.0", server).is_empty(), "an address found by searching for it");
        let network = Perms { see_network: true, ..server };
        assert_eq!(log_as(&c, "", network)[0], (5, Some("IP address: 203.0.113.9".into())));
        let everyone = Perms { see_everyone: true, ..network };
        assert_eq!(log_as(&c, "", everyone).iter().map(|r| r.0).collect::<Vec<_>>(), [5, 4, 3, 2, 1]);
        assert_eq!(log_as(&c, "203.0", everyone).len(), 2);
        assert_eq!(log_as(&c, "", Perms { see_network: false, ..everyone })[1], (4, None), "a failed sign-in's address without see_network");
    }

    /// A title the library no longer has is described from its plays: the reader's own without see_everyone, or the page
    /// told them that somebody else had played it.
    #[test]
    fn a_title_the_library_lost_is_described_from_plays_the_reader_may_see() {
        let c = conn();
        c.execute("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES ('live', 'u2', 'bob', 'gone', 'Sintel', 'Movie', 1, 2, 1)", []).unwrap();
        assert_eq!(removed_title(&c, "gone", None).unwrap().and_then(|t| t.get("name").cloned()), Some(json!("Sintel")));
        assert!(removed_title(&c, "gone", Some("u1")).unwrap().is_none(), "bob's play, read by alice");
        assert!(removed_title(&c, "gone", Some("u2")).unwrap().is_some());
    }

    /// Who used a device last, and when, is somebody's activity: see_everyone's, unless it was the reader.
    #[test]
    fn the_server_page_names_a_device_s_last_user_only_with_see_everyone() {
        use crate::auth::Perms;
        let c = server_log();
        c.execute_batch(
            "INSERT INTO devices(device_id, device_name, client, user_id, last_user_name, first_seen, last_seen) VALUES
               ('d1', 'Living room', 'Jellyfin Web', 'u1', 'alice', 0, 100), ('d2', 'Phone', 'Findroid', 'u2', 'bob', 0, 200);",
        )
        .unwrap();
        let named = |perms| -> Vec<(Option<String>, bool)> {
            server_devices(&c, "u1", perms).unwrap().iter().map(|d| (d["last_user_name"].as_str().map(str::to_string), d["last_seen"].is_null())).collect()
        };
        let server = Perms { see_server: true, ..Default::default() };
        assert_eq!(named(server), vec![(None, true), (Some("alice".into()), false)]);
        assert_eq!(named(Perms { see_everyone: true, ..server }), vec![(Some("bob".into()), false), (Some("alice".into()), false)]);
    }

    /// Failed sign-ins name whoever was tried and where from: somebody else's, so see_everyone, and the address see_network's.
    #[test]
    fn failed_sign_ins_in_the_insights_need_see_everyone_and_their_addresses_see_network() {
        use crate::auth::Perms;
        let c = server_log();
        let scope = |perms| Scope { days: 0, span: None, since: None, until: None, before: None, user_ids: vec![], library_id: None, min_play_s: 0, perms, access: crate::access::Access::everything(), viewer: None };
        let server = Perms { see_server: true, ..Default::default() };
        assert!(insight_failed_logins(&c, &scope(server)).unwrap().is_empty());
        assert!(insight_failed_logins(&c, &scope(Perms { see_network: true, ..server })).unwrap().is_empty());
        let without_address = insight_failed_logins(&c, &scope(Perms { see_everyone: true, ..server })).unwrap();
        assert_eq!(without_address[0]["overview"], json!("Failed login try from carol"));
        let all = insight_failed_logins(&c, &scope(Perms { see_everyone: true, see_network: true, ..server })).unwrap();
        assert_eq!(all[0]["overview"], json!("Failed login try from carol · IP address: 203.0.113.7"));
    }

    /// Sizes that add up past what a number holds (planted by an import, or a server's nonsense) make a total no bigger
    /// than the most it can be, never an error: two such sizes broke the library pages for good.
    #[test]
    fn sizes_that_add_up_past_any_number_do_not_break_the_make_up() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO items(id, library_id, type, name, size_bytes, runtime_s, container, removed, updated_at) VALUES
               ('m1', 'films', 'Movie', 'Big Buck Bunny', 9000000000000000000, 600, 'mkv', 0, 0),
               ('m2', 'films', 'Movie', 'Sintel',         9000000000000000000, 900, 'mkv', 0, 0),
               ('m3', 'films', 'Movie', 'Tears of Steel', 9000000000000000000, 900, 'mp4', 0, 0);",
        )
        .unwrap();
        let d = library_make_up(&c, &[], None, &crate::access::Access::everything()).expect("the make-up of a library with sizes that overflow");
        assert_eq!(d["totals"]["size_bytes"].as_i64(), Some(i64::MAX));
    }

    /// "What your library is made of" for the libraries a person picked: one, several or (naming none) all of them, and a
    /// library nobody has is nothing, never everything.
    #[test]
    fn the_make_up_counts_only_the_libraries_picked() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO items(id, library_id, type, name, size_bytes, runtime_s, video_codec, container, removed, updated_at) VALUES
               ('m1', 'films', 'Movie',   'Big Buck Bunny', 100, 600, 'h264', 'mkv', 0, 0),
               ('m2', 'films', 'Movie',   'Sintel',         200, 900, 'hevc', 'mkv', 0, 0),
               ('e1', 'shows', 'Episode', 'Pilot',           50, 1500, 'h264', 'mp4', 0, 0),
               ('a1', 'music', 'Audio',   'Intro',            5, 120, NULL, 'flac', 0, 0);",
        )
        .unwrap();
        let files = |libs: &[&str]| {
            let libs: Vec<String> = libs.iter().map(|s| s.to_string()).collect();
            let d = library_make_up(&c, &libs, None, &crate::access::Access::everything()).unwrap();
            (d["totals"]["files"].as_i64().unwrap(), d["totals"]["size_bytes"].as_i64().unwrap())
        };
        assert_eq!(files(&[]), (4, 355));
        assert_eq!(files(&["films"]), (2, 300));
        assert_eq!(files(&["films", "shows"]), (3, 350));
        assert_eq!(files(&["nowhere"]), (0, 0));
        let both = library_make_up(&c, &["films".into(), "music".into()], None, &crate::access::Access::everything()).unwrap();
        assert_eq!(both["containers"], json!([{ "name": "mkv", "count": 2, "size_bytes": 300 }, { "name": "flac", "count": 1, "size_bytes": 5 }]));
        assert_eq!(both["largest"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect::<Vec<_>>(), ["m2", "m1"]);
    }

    /// "Never watched" is nobody's plays and nobody's played flag, which says who watched what; without see_everyone it is
    /// the reader's own, as every other count is.
    #[test]
    fn never_watched_is_the_reader_s_own_without_see_everyone() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO items(id, library_id, type, name, size_bytes, removed, updated_at) VALUES
               ('m1', 'films', 'Movie', 'Big Buck Bunny', 100, 0, 0), ('m2', 'films', 'Movie', 'Sintel', 200, 0, 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
               VALUES ('live', 'bob', 'bob', 'm1', 'Big Buck Bunny', 'Movie', 100, 700, 600);
             INSERT INTO user_items(user_id, item_id, played) VALUES ('bob', 'm2', 1);",
        )
        .unwrap();
        let never = |viewer: Option<&str>| library_make_up(&c, &[], viewer, &crate::access::Access::everything()).unwrap()["unwatched"]["count"].as_i64().unwrap();
        assert_eq!(never(None), 0, "with see_everyone: bob watched both");
        assert_eq!(never(Some("alice")), 2, "alice has watched neither, and is not told that bob has");
        assert_eq!(never(Some("bob")), 0);
    }

    /// The address names libraries as a comma list, the way every filter here does; one id still means that one.
    #[test]
    fn the_make_up_reads_libraries_from_a_comma_list() {
        assert_eq!(make_up_libraries(Some("A-1, b2,a-1")), vec!["1:a1".to_string(), "1:b2".to_string()]);
        assert!(make_up_libraries(Some("")).is_empty());
        assert!(make_up_libraries(None).is_empty());
    }

    /// The months are local, so the oldest begins at local midnight: cut at the month's start in UTC, a server east of it
    /// left out what came in its first hours. (In UTC the two are the same.)
    #[test]
    fn the_oldest_month_of_added_begins_at_local_midnight() {
        let c = conn();
        let first: i64 = c.query_row("SELECT CAST(strftime('%s', 'now', 'localtime', 'start of month', '-23 months', 'utc') AS INTEGER)", [], |r| r.get(0)).unwrap();
        for (id, at) in [("before", first - 1), ("first", first), ("soon", first + 1800)] {
            c.execute("INSERT INTO items(id, library_id, type, name, date_created, updated_at) VALUES (?1, 'l', 'Movie', ?1, ?2, 0)", crate::db::rusqlite::params![id, at]).unwrap();
        }
        let v = library_make_up(&c, &["l".into()], None, &crate::access::Access::everything()).unwrap();
        assert_eq!((v["added"].as_array().unwrap().len(), &v["added"][0]["count"]), (24, &json!(2)));
    }

    /// The Languages card of a show and of a season, as it read before the rule became one function: files only (a size),
    /// removed episodes left out, season 0 counted, and languages by episodes, then by how early in the track list, then
    /// by code.
    #[test]
    fn the_languages_card_counts_episodes_per_language() {
        let c = crate::db::test_conn();
        c.execute_batch(
            r#"INSERT INTO items(id, type, name, series_id, season_id, parent_index_number, size_bytes, removed, audio_languages, subtitle_languages, updated_at) VALUES
                 ('e1', 'Episode', 'One',   's', 's1', 1, 10, 0, '["jpn","eng","fre"]', '["eng"]', 0),
                 ('e2', 'Episode', 'Two',   's', 's1', 1, 10, 0, '["jpn","eng"]', NULL, 0),
                 ('e3', 'Episode', 'Three', 's', 's2', 2, 10, 0, '["ger","jpn"]', '["eng","ger"]', 0),
                 ('e4', 'Episode', 'Four',  's', 's2', 2, NULL, 0, '["spa"]', NULL, 0),
                 ('e5', 'Episode', 'Five',  's', 's2', 2, 10, 1, '["ita"]', NULL, 0),
                 ('e6', 'Episode', 'Six',   's', 's0', 0, 10, 0, '["dan"]', NULL, 0),
                 ('e7', 'Episode', 'Seven', 's', 's2', 2, 10, 0, NULL, NULL, 0);"#,
        )
        .unwrap();
        assert_eq!(
            language_coverage(&c, "Series", "s", &crate::access::Access::everything()).unwrap(),
            Some(json!({ "episodes": 5,
                "audio": [{ "code": "jpn", "episodes": 3 }, { "code": "eng", "episodes": 2 }, { "code": "dan", "episodes": 1 }, { "code": "ger", "episodes": 1 }, { "code": "fre", "episodes": 1 }],
                "subtitles": [{ "code": "eng", "episodes": 2 }, { "code": "ger", "episodes": 1 }] }))
        );
        assert_eq!(
            language_coverage(&c, "Season", "s2", &crate::access::Access::everything()).unwrap(),
            Some(json!({ "episodes": 2, "audio": [{ "code": "ger", "episodes": 1 }, { "code": "jpn", "episodes": 1 }], "subtitles": [{ "code": "eng", "episodes": 1 }, { "code": "ger", "episodes": 1 }] }))
        );
        assert_eq!(language_coverage(&c, "Season", "nothing", &crate::access::Access::everything()).unwrap(), None, "no file, no card");
        assert_eq!(language_coverage(&c, "Movie", "e1", &crate::access::Access::everything()).unwrap(), None, "a film has tracks of its own");
    }

    /// Plays in the language the title was made in, beside those in another. The show's language goes before the
    /// episode's own, which Jellyfin's providers often have wrong (an anime's episodes as English); a play whose title or
    /// track nobody named a language for is in neither, and so is music.
    #[test]
    fn plays_are_counted_by_whether_they_were_in_the_original_language() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO items(id, type, name, series_id, original_language, updated_at) VALUES
               ('s', 'Series', 'Anime', NULL, 'jpn', 0), ('e1', 'Episode', 'One', 's', 'eng', 0), ('e2', 'Episode', 'Two', 'gone', 'kor', 0),
               ('f', 'Movie', 'Film', NULL, 'fra', 0), ('u', 'Movie', 'Nobody said', NULL, NULL, 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, series_id, item_name, item_type, started_at, ended_at, duration_s, video_codec, audio_language) VALUES
               ('live', 'u1', 'a', 'e1', 's', 'One', 'Episode', 100, 200, 100, 'h264', 'jpn'),
               ('live', 'u1', 'a', 'e1', 's', 'One', 'Episode', 300, 350, 50, 'h264', 'eng'),
               ('live', 'u1', 'a', 'e2', 'gone', 'Two', 'Episode', 400, 410, 10, 'h264', 'kor'),
               ('live', 'u1', 'a', 'f', NULL, 'Film', 'Movie', 500, 505, 5, 'h264', 'fre'),
               ('live', 'u1', 'a', 'f', NULL, 'Film', 'Movie', 600, 700, 100, 'h264', 'und'),
               ('live', 'u1', 'a', 'f', NULL, 'Film', 'Movie', 800, 900, 100, 'h264', NULL),
               ('live', 'u1', 'a', 'u', NULL, 'Nobody said', 'Movie', 900, 999, 99, 'h264', 'eng'),
               ('live', 'u1', 'a', 'f', NULL, 'Song', 'Audio', 900, 999, 99, NULL, 'fra');",
        )
        .unwrap();
        assert_eq!(original_audio(&c, &Cond::default()).unwrap(), vec![json!({ "name": "original", "plays": 3, "watch_s": 115 }), json!({ "name": "another", "plays": 1, "watch_s": 50 })]);
        let none = Cond::default().with("p.user_id = ?", "u2".to_string());
        assert!(original_audio(&c, &none).unwrap().is_empty(), "nothing measured, nothing said");
    }

    fn caller(id: &str, see_everyone: bool) -> AuthUser {
        let perms = crate::auth::Perms { see_everyone, ..Default::default() };
        AuthUser { id: id.to_string(), name: "x".into(), is_admin: false, perms, credential: Default::default(), ip: None }
    }

    /// `/now-playing` as one person is answered it, whichever transport asks: groups are marked over everybody's
    /// streams first, so a companion shows on a card whose owner may not see the companion's own stream.
    #[test]
    fn now_playing_marks_companions_before_it_narrows_to_the_caller() {
        let stream = |user: &str, name: &str| {
            json!({ "key": format!("k-{user}"), "user_id": user, "user_name": name, "item_id": "i1", "position_s": 100, "started_at": 1000, "remote_ip": "192.168.1.10", "is_local": true })
        };
        let mut sessions = vec![stream("u1", "alice"), stream("u2", "bob")];
        crate::groups::mark_live(&mut sessions, 60);

        let bob = now_playing_for(&sessions, &caller("u2", false));
        let list = bob["sessions"].as_array().unwrap();
        assert_eq!(list.len(), 1, "without see_everyone only one's own streams");
        assert_eq!((list[0]["user_id"].as_str(), list[0]["group"]["size"].as_i64()), (Some("u2"), Some(2)), "but who one watches with");
        assert_eq!(list[0]["remote_ip"], Value::Null, "an address needs see_network");
        assert_eq!(list[0]["is_local"], Value::Null, "and so does whether it is at home");

        let mut all = caller("u3", true);
        all.perms.see_network = true;
        let everyone = now_playing_for(&sessions, &all);
        assert_eq!(everyone["sessions"].as_array().unwrap().len(), 2);
        assert_eq!(everyone["sessions"][0]["remote_ip"], "192.168.1.10");
        assert_eq!(everyone["sessions"][0]["is_local"], true);
        assert!(everyone["sessions"][0].get("group_seen_alone").is_none(), "the narrower reading is never answered");

        // A position anybody may seek to names nobody for whoever may see only themselves.
        let mut seeking = vec![stream("u1", "alice"), json!({ "key": "k-u2", "user_id": "u2", "user_name": "bob", "item_id": "i1", "position_s": 100, "started_at": 9000 })];
        crate::groups::mark_live(&mut seeking, 60);
        let bob = now_playing_for(&seeking, &caller("u2", false));
        assert!(bob["sessions"][0].get("group").is_none() && bob["sessions"][0].get("group_seen_alone").is_none(), "{bob}");
    }

    /// The status bar's numbers, scoped as `/summary` scopes them: one's own plays and streams without see_everyone.
    #[tokio::test]
    async fn the_summary_counts_only_the_callers_own_without_see_everyone() {
        let app = crate::state::test_app();
        app.db
            .call(|c| {
                c.execute_batch(
                    "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
                       ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 100, 700, 600),
                       ('live', 'u2', 'bob',   'i1', 'Big Buck Bunny', 'Movie', 900, 1500, 600),
                       ('live', 'u2', 'bob',   'i1', 'Big Buck Bunny', 'Movie', 2000, 2600, 600);",
                )?;
                Ok(())
            })
            .await
            .unwrap();
        *app.live.write().unwrap() = vec![json!({ "user_id": "u1" }), json!({ "user_id": "u2" })];
        app.collector.write().unwrap().active_sessions = 2;

        let alice = summary_for(&app, &caller("u1", false)).await.unwrap();
        assert_eq!((alice["plays_total"].as_i64(), alice["active_sessions"].as_i64()), (Some(1), Some(1)));
        let everyone = summary_for(&app, &caller("u3", true)).await.unwrap();
        assert_eq!((everyone["plays_total"].as_i64(), everyone["active_sessions"].as_i64()), (Some(3), Some(2)));
        assert_eq!(everyone["version"], env!("CARGO_PKG_VERSION"));
    }

    /// What the Playback page calls the hardware a transcode used: Jellyfin's "none" and a server that said nothing are both
    /// Software there, as they always were.
    #[test]
    fn the_hardware_chart_reads_none_and_nothing_alike_as_software() {
        let c = Connection::open_in_memory().unwrap();
        let named = |t: &str| -> String { c.query_row(&format!("SELECT {HW_ACCEL_SQL} FROM (SELECT ?1 AS transcode) p"), [t], |r| r.get(0)).unwrap() };
        assert_eq!(named(r#"{"hw_accel":"none"}"#), "Software");
        assert_eq!(named(r#"{"hw_accel":null}"#), "Software");
        assert_eq!(named("{}"), "Software");
        assert_eq!(named(r#"{"hw_accel":"vaapi"}"#), "vaapi");
    }

    #[test]
    fn a_filter_can_name_several_values_and_nothing_it_should_not() {
        assert_eq!(many(Some("Movie,Episode")), ["Movie", "Episode"]);
        // Spelt the way a URL really arrives: spaces around the commas, a trailing one, repeats.
        assert_eq!(many(Some(" Movie , Episode , ")), ["Movie", "Episode"]);
        assert_eq!(many(Some("Movie,Movie,Episode")), ["Movie", "Episode"]);
        // Nothing asked for is not a filter at all, which is how "All" is spelt.
        for none in [None, Some(""), Some(","), Some("   "), Some(",,,")] {
            assert!(many(none).is_empty(), "{none:?}");
        }
        // A caller cannot make the SQL arbitrarily long by naming thousands of values.
        assert_eq!(many(Some(&(0..500).map(|i| i.to_string()).collect::<Vec<_>>().join(","))).len(), 50);
    }

    #[test]
    fn whose_plays_a_request_may_be_about_is_decided_in_one_place() {
        // With "see everyone": the people asked for, or everybody when nobody is named.
        assert_eq!(pinned_users(&caller("me", true), &[]), Vec::<String>::new());
        assert_eq!(pinned_users(&caller("me", true), &["a".into(), "b".into()]), ["1:a", "1:b"]);
        // Ids are normalised and repeats collapse, so the SQL cannot be padded out.
        assert_eq!(pinned_users(&caller("me", true), &["A-B".into(), "ab".into(), "".into()]), ["1:ab"]);
        // Without it: always exactly themselves, whoever the URL names, however many.
        assert_eq!(pinned_users(&caller("me", false), &[]), ["me"]);
        assert_eq!(pinned_users(&caller("me", false), &["someone".into()]), ["me"]);
        assert_eq!(pinned_users(&caller("me", false), &["someone".into(), "me".into(), "other".into()]), ["me"]);
    }

    // ---- v1.8: playback insights

    fn everyone() -> Scope {
        Scope { days: 0, span: None, since: None, until: None, before: None, user_ids: vec![], library_id: None, min_play_s: 0, perms: crate::auth::Perms::ALL, access: crate::access::Access::everything(), viewer: None }
    }

    /// The view itself, the window before it and the plays of any length are one scope: the same people, the same
    /// library. Each typed the filters out, and one added to the first would not have reached the broken-file list.
    #[test]
    fn every_view_of_a_scope_carries_the_same_people_and_library() {
        let scope = Scope { user_ids: vec!["u1".into(), "u2".into()], library_id: Some("films".into()), min_play_s: 30, since: Some(2000), before: Some(1000), ..everyone() };
        let said = |c: Cond| (c.sql(), c.args);
        let (u1, u2, films): (SqlValue, SqlValue, SqlValue) = ("u1".to_string().into(), "u2".to_string().into(), "films".to_string().into());
        assert_eq!(said(scope.cond()), ("WHERE p.user_id IN (?, ?) AND p.library_id = ? AND p.duration_s >= ? AND p.started_at >= ?".to_string(), vec![u1.clone(), u2.clone(), films.clone(), 30.into(), 2000.into()]));
        assert_eq!(said(scope.cond_any_length()), ("WHERE p.user_id IN (?, ?) AND p.library_id = ? AND p.started_at >= ?".to_string(), vec![u1.clone(), u2.clone(), films.clone(), 2000.into()]));
        assert_eq!(
            said(scope.previous_cond().unwrap()),
            ("WHERE p.user_id IN (?, ?) AND p.library_id = ? AND p.duration_s >= ? AND p.started_at >= ? AND p.started_at < ?".to_string(), vec![u1.clone(), u2.clone(), films, 30.into(), 1000.into(), 2000.into()])
        );
        assert_eq!(said(scope.whose()), ("WHERE p.user_id IN (?, ?)".to_string(), vec![u1, u2]));
        // Nothing asked is no filter at all, and all time has no window before it.
        let all = everyone();
        assert_eq!((said(all.cond()), said(all.cond_any_length()), said(all.whose())), ((String::new(), vec![]), (String::new(), vec![]), (String::new(), vec![])));
        assert!(all.previous_cond().is_none());
    }

    /// How far plays got is said in bands, named where they are counted: on the database's thread, which is handed the
    /// language of the request it works for (`Db::call`).
    #[test]
    fn how_far_plays_got_is_named_in_the_requests_language() {
        let c = conn();
        let names = |lang: &'static str| -> Vec<String> {
            crate::i18n::within(lang, || insight_completion(&c, &everyone())).unwrap().iter().map(|b| b["name"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(names("nb-NO"), ["Under 10 %", "10–50 %", "50–90 %", "Fullført (90 %+)"]);
        assert_eq!(names("en-GB")[3], "Finished (90%+)");
    }

    /// A Tautulli viewing runs from its first start to its last stop, however many days it waited in between, and says
    /// nothing of when it stood still: three films finished twenty days later were three streams at once for weeks.
    #[test]
    fn a_tautulli_viewing_is_no_stream_of_its_whole_span() {
        let c = conn();
        c.execute_batch("DELETE FROM playbacks").unwrap();
        // Counted from noon: from this very moment, the live play ran past midnight in the half hour from half past eight.
        let now: i64 = c.query_row("SELECT CAST(strftime('%s', date('now', 'localtime') || ' 12:00:00', 'utc') AS INTEGER)", [], |r| r.get(0)).unwrap();
        for (n, source) in ["tautulli", "tautulli", "tautulli", "live"].iter().enumerate() {
            let from = now - 40 * 86_400 + n as i64 * 3_600;
            let to = if *source == "live" { from + 1_800 } else { from + 20 * 86_400 + 1_800 };
            c.execute("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, play_method, started_at, ended_at, duration_s) VALUES (?1, 'u1', 'alice', ?2, 'A film', 'Movie', 'DirectPlay', ?3, ?4, 3600)",
                crate::db::rusqlite::params![source, format!("i{n}"), from, to]).unwrap();
        }
        let scope = Scope { days: 60, ..everyone() }.resolve(&c).unwrap();
        let v = concurrency(&c, &scope, &scope.cond()).unwrap();
        assert_eq!((v["peak"].as_i64(), v["peak_direct_plays"].as_i64()), (Some(1), Some(1)), "the live play alone");
        assert_eq!(v["series"].as_array().unwrap().iter().filter(|d| d["peak"] != 0).count(), 1);
    }

    /// A stream that runs past midnight is live on the day after too: two from half past eleven to two read as a day with
    /// nobody on it. One that ends at midnight is not on the next day, and one between two midnights is on every day between.
    #[test]
    fn a_stream_past_midnight_counts_on_the_day_it_runs_into() {
        let c = conn();
        c.execute_batch("DELETE FROM playbacks").unwrap();
        let at = |day: i64, clock: &str| -> i64 {
            c.query_row(&format!("SELECT CAST(strftime('%s', date('now', 'localtime', '-{day} days') || ' {clock}', 'utc') AS INTEGER)"), [], |r| r.get(0)).unwrap()
        };
        let play = |from: i64, to: i64, method: &str| {
            c.execute("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, play_method, started_at, ended_at, duration_s) VALUES ('live', 'u1', 'alice', 'i1', 'Sintel', 'Movie', ?3, ?1, ?2, ?2 - ?1)",
                crate::db::rusqlite::params![from, to, method]).unwrap();
        };
        play(at(8, "23:30:00"), at(7, "02:00:00"), "Transcode");
        play(at(8, "23:30:00"), at(7, "00:00:00"), "DirectPlay");
        play(at(8, "23:45:00"), at(7, "01:00:00"), "DirectPlay");
        play(at(5, "12:00:00"), at(3, "12:00:00"), "DirectPlay");
        let of = |days: i64| {
            let scope = Scope { days, ..everyone() }.resolve(&c).unwrap();
            concurrency(&c, &scope, &scope.cond()).unwrap()
        };
        let v = of(9);
        let peaks: Vec<i64> = v["series"].as_array().unwrap().iter().map(|d| d["peak"].as_i64().unwrap()).collect();
        assert_eq!(peaks, [3, 2, 0, 1, 1, 1, 0, 0, 0], "{}", v["series"]);
        assert_eq!(v["series"][1]["by"], json!({ "Transcode": 1, "DirectStream": 0, "DirectPlay": 1 }));
        assert_eq!((v["peak"].as_i64(), v["peak_at"].as_i64()), (Some(3), Some(at(8, "23:45:00"))));
        // By the week the same: a stream from Sunday evening into Monday is in both weeks.
        c.execute_batch("DELETE FROM playbacks").unwrap();
        let sunday: i64 = c.query_row("SELECT CAST(strftime('%s', date('now', 'localtime', 'weekday 0', '-14 days') || ' 23:00:00', 'utc') AS INTEGER)", [], |r| r.get(0)).unwrap();
        play(sunday, sunday + 7200, "DirectPlay");
        let v = of(200);
        assert_eq!(v["bucket"], "week");
        assert_eq!(v["series"].as_array().unwrap().iter().map(|d| d["peak"].as_i64().unwrap()).sum::<i64>(), 2);
    }

    /// Noon today, local time: a play "a minute ago" is yesterday's in the first minute of a day, and a test that asks for
    /// today then fails.
    fn today_at_noon(c: &Connection) -> i64 {
        c.query_row("SELECT CAST(strftime('%s', date('now', 'localtime') || ' 12:00:00', 'utc') AS INTEGER)", [], |r| r.get(0)).unwrap()
    }

    fn span(from: Option<Date>, to: Option<Date>) -> Scope {
        Scope { span: Some(Span { from, to }), ..everyone() }
    }

    /// Days somebody picked are whole local days, the first and the last included, and everything a page shows is of them
    /// alone: the totals, the columns, the streams at once, the evenings together, the failed sign-ins.
    #[test]
    fn a_span_counts_both_its_ends_and_nothing_outside() {
        let c = conn();
        c.execute_batch("DELETE FROM playbacks; DELETE FROM server_events").unwrap();
        let today = dates::day(&c.query_row("SELECT date('now', 'localtime')", [], |r| r.get::<_, String>(0)).unwrap()).unwrap();
        let (first, last) = (today - 20.days(), today - 11.days());
        let at = |day: Date, clock: &str| -> i64 { c.query_row("SELECT CAST(strftime('%s', ?1 || ' ' || ?2, 'utc') AS INTEGER)", [day.to_string(), clock.to_string()], |r| r.get(0)).unwrap() };
        let moments = [(first - 1.days(), "23:59:00"), (first, "00:00:00"), (last, "23:59:59"), (last + 1.days(), "00:00:00"), (today, "00:00:00")];
        for (i, (day, clock)) in moments.into_iter().enumerate() {
            let from = at(day, clock);
            for user in ["u1", "u2"] {
                c.execute("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, play_method, started_at, ended_at, duration_s, group_id) VALUES ('live', ?1, ?1, 'i1', 'Sintel', 'Movie', 'DirectPlay', ?2, ?2 + 1200, 1200, ?3)",
                    crate::db::rusqlite::params![user, from, i as i64 + 1]).unwrap();
            }
            c.execute("INSERT INTO server_events(id, date, name, type, severity) VALUES (?1, ?2, 'Failed login try from carol', 'AuthenticationFailed', 'Error')", crate::db::rusqlite::params![i as i64 + 1, from]).unwrap();
        }

        let scope = span(Some(first), Some(last)).resolve(&c).unwrap();
        assert_eq!(scope.days, 10, "how many days it is of");
        assert_eq!(totals(&c, &scope.cond()).unwrap()["plays"], 4, "the two evenings inside");
        let (days, bucket) = daily(&c, &scope, &scope.cond()).unwrap();
        assert_eq!((days.len(), bucket.name()), (10, "day"));
        assert_eq!((days[0]["date"].as_str(), days[9]["date"].as_str()), (Some(first.to_string().as_str()), Some(last.to_string().as_str())), "the columns end where the span does, not today");
        assert_eq!(concurrency(&c, &scope, &scope.cond()).unwrap()["series"].as_array().unwrap().len(), 10);
        assert_eq!(insight_failed_logins(&c, &scope).unwrap().len(), 2);
        let together = crate::groups::answer(&c, &scope).unwrap();
        assert_eq!((together["totals"]["sessions"].as_i64(), together["series"].as_array().unwrap().len()), (Some(2), 10), "{together}");

        // Compared with as many days right before, which end where these begin.
        let before = scope.previous_cond().expect("a span has days before it");
        assert_eq!(totals(&c, &before).unwrap()["plays"], 2, "the evening before the first day");
        assert_eq!(scope.before, Some(at(first - 10.days(), "00:00:00")));
        // A profile's four figures are of today, a week, a month and everything, whatever a page is narrowed to.
        assert_eq!(spans(&c, &scope).unwrap().last().unwrap()["plays"], 10);
    }

    /// What an address may ask for is held to days there can be plays on, so that no address draws a million empty columns.
    #[test]
    fn a_span_is_held_to_days_there_are() {
        let c = conn();
        let today = dates::day(&c.query_row("SELECT date('now', 'localtime')", [], |r| r.get::<_, String>(0)).unwrap()).unwrap();
        let of = |from: Option<Date>, to: Option<Date>| {
            let s = span(from, to).resolve(&c).unwrap();
            let day = |at: i64| c.query_row("SELECT date(?1, 'unixepoch', 'localtime')", [at], |r| r.get::<_, String>(0)).unwrap();
            (s.since.map(day), s.until.map(|u| day(u - 1)), s.days)
        };
        let said = |d: Date| Some(d.to_string());
        let week = today - 6.days();
        assert_eq!(of(Some(week), None), (said(week), said(today), 7), "from a day on, until today");
        assert_eq!(of(None, Some(week)), (None, said(week), 0), "everything until a day");
        assert_eq!(of(Some(today), Some(week)), (said(week), said(today), 7), "the two ends the other way round");
        assert_eq!(of(Some(week), Some(today + 400.days())), (said(week), said(today), 7), "nothing is played tomorrow");
        assert_eq!(of(Some(today + 5.days()), Some(today + 9.days())), (said(today), said(today), 1));
        assert_eq!(of(Some(dates::day("0001-01-01").unwrap()), Some(today)).2, 36_500, "no further back than `days` goes");
        assert!(span(None, Some(week)).resolve(&c).unwrap().previous_cond().is_none(), "nothing is before everything");
        // It wins over a number of days beside it.
        assert_eq!(Scope { days: 30, ..span(Some(week), None) }.resolve(&c).unwrap().days, 7);
    }

    /// A day in an address is written one way; anything else is refused like a `days` that is no number.
    #[test]
    fn a_day_in_an_address_is_a_day() {
        let read = |q: &str| axum::extract::Query::<FilterQuery>::try_from_uri(&format!("/api/stats/overview?{q}").parse().unwrap()).map(|q| q.0);
        let q = read("from=2026-10-01&to=2026-10-31").unwrap();
        assert_eq!((q.from.map(|d| d.0.to_string()), q.to.map(|d| d.0.to_string())), (Some("2026-10-01".into()), Some("2026-10-31".into())));
        for wrong in ["from=yesterday", "from=2026-02-30", "to=31.10.2026", "from="] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }

    /// The window before begins at a local midnight like the window itself. Counted back in days of 86,400 seconds it began
    /// an hour early or late whenever the clocks changed in between, and a play in that hour was in no window or in both.
    /// (Only a time zone with such a change can tell: in UTC the two are the same.)
    #[test]
    fn the_window_before_begins_at_a_local_midnight() {
        let c = conn();
        for days in 1..=400 {
            let scope = Scope { days, ..everyone() }.resolve(&c).unwrap();
            let day = |at: i64| -> String { c.query_row("SELECT date(?1, 'unixepoch', 'localtime')", [at], |r| r.get(0)).unwrap() };
            let first: String = c.query_row("SELECT date('now', 'localtime', ?1)", [format!("-{} days", 2 * days - 1)], |r| r.get(0)).unwrap();
            let before = scope.before.unwrap();
            assert!(day(before) == first && day(before - 1) < first, "{days} days: {first} does not begin at {before}");
        }
        assert!(everyone().resolve(&c).unwrap().previous_cond().is_none(), "all time has nothing before it");
    }

    #[test]
    fn concurrency_is_the_most_streams_at_once_overall_and_per_day() {
        let c = crate::db::test_conn();
        let at = |sql: &str| -> i64 { c.query_row(&format!("SELECT CAST(strftime('%s', {sql}, 'utc') AS INTEGER)"), [], |r| r.get(0)).unwrap() };
        let (y, t) = (at("date('now', 'localtime', '-1 day') || ' 10:00:00'"), at("date('now', 'localtime') || ' 00:00:30'"));
        c.execute(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, play_method, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 'Transcode',  ?1,        ?1 + 3600, 3600),
               ('live', 'u2', 'bob',   'i2', 'Sintel',         'Movie', 'DirectPlay', ?1 + 1800, ?1 + 5400, 3600),
               -- starts the second the one before it ends: one stream after another, not two at once
               ('live', 'u2', 'bob',   'i3', 'Tears of Steel', 'Movie', 'DirectPlay', ?1 + 5400, ?1 + 7200, 1800),
               ('live', 'u1', 'alice', 'i2', 'Sintel',         'Movie', 'DirectPlay', ?2,        ?2 + 60,   60)",
            [y, t],
        )
        .unwrap();
        let scope = Scope { days: 2, ..everyone() }.resolve(&c).unwrap();
        let v = concurrency(&c, &scope, &scope.cond()).unwrap();
        assert_eq!((v["peak"].as_i64(), v["peak_at"].as_i64(), v["peak_transcodes"].as_i64()), (Some(2), Some(y + 1800), Some(1)));
        let day = |s: i64| -> String { c.query_row("SELECT date(?1, 'unixepoch', 'localtime')", [s], |r| r.get(0)).unwrap() };
        let series: Vec<Value> = v["series"].as_array().unwrap().iter().map(|b| json!({ "date": b["date"], "peak": b["peak"] })).collect();
        assert_eq!(series, vec![json!({ "date": day(y), "peak": 2 }), json!({ "date": day(t), "peak": 1 })]);
    }

    /// `parts=` names the insights a page wants, so one that draws only the peak does not wait for the other passes. Only
    /// names it knows reach the work; none known, or none named, is all of them.
    #[test]
    fn insights_are_worked_out_only_for_the_parts_asked() {
        assert_eq!(insight_parts(None), INSIGHTS.to_vec());
        assert_eq!(insight_parts(Some("concurrency")), vec!["concurrency"]);
        assert_eq!(insight_parts(Some("genres,nonsense,concurrency")), vec!["concurrency", "genres"], "in their own order, the unknown left out");
        assert_eq!(insight_parts(Some("nonsense")), INSIGHTS.to_vec());
    }

    /// The Graphs page stacks plays by weekday and by hour by kind of media: the heatmap says each kind's, which add up to it.
    #[test]
    fn the_heatmap_splits_weekdays_and_hours_by_kind_of_media() {
        let c = crate::db::test_conn();
        let at = |sql: &str| -> i64 { c.query_row(&format!("SELECT CAST(strftime('%s', {sql}, 'utc') AS INTEGER)"), [], |r| r.get(0)).unwrap() };
        // 2026-10-05 is a Monday.
        let (mon20, mon21, tue20) = (at("'2026-10-05 20:10:00'"), at("'2026-10-05 21:10:00'"), at("'2026-10-06 20:10:00'"));
        c.execute(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie',   ?1, ?1 + 600, 600),
               ('live', 'u1', 'alice', 'e1', 'Pilot',          'Episode', ?2, ?2 + 300, 300),
               ('live', 'u1', 'alice', 'e2', 'Second',         'Episode', ?3, ?3 + 300, 300),
               ('live', 'u1', 'alice', 'b1', 'A book',         'AudioBook', ?3, ?3 + 60, 60)",
            [mon20, mon21, tue20],
        )
        .unwrap();
        let v = heatmap(&c, &Scope { days: 0, ..everyone() }.resolve(&c).unwrap().cond()).unwrap();
        let t = &v["by_type"];
        assert_eq!((t["Movie"]["weekday"][0].clone(), t["Movie"]["hour"][20].clone()), (json!([1, 600]), json!([1, 600])));
        assert_eq!((t["Episode"]["weekday"][0].clone(), t["Episode"]["weekday"][1].clone(), t["Episode"]["hour"][20].clone(), t["Episode"]["hour"][21].clone()),
                   (json!([1, 300]), json!([1, 300]), json!([1, 300]), json!([1, 300])));
        assert_eq!(t["Other"]["weekday"][1], json!([1, 60]), "anything else is Other");
        assert_eq!(t["Audio"]["hour"].as_array().unwrap().len(), 24);
        assert_eq!(v["plays"][0][20], 1, "the grid is as it was");
    }

    /// The Users table says what each person last played, on which app and player, and from which address: that one only
    /// for whoever may see addresses, as everywhere.
    #[test]
    fn a_person_says_what_where_and_on_what_they_last_played() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alice', 0, 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, client, device_name, remote_ip, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 'Jellyfin Web', 'Firefox', '192.168.1.10', 100, 700, 600),
               ('live', 'u1', 'alice', 'i2', 'Sintel', 'Movie', 'Jellyfin Android TV', 'Living Room TV', '192.168.1.23', 800, 1400, 600);",
        )
        .unwrap();
        let last = |see_network: bool| -> Vec<Value> {
            let scope = Scope { perms: crate::auth::Perms { see_network, ..crate::auth::Perms::ALL }, ..everyone() }.resolve(&c).unwrap();
            let r = user_rows(&c, &scope, None).unwrap().into_iter().next().unwrap();
            ["last_item_id", "last_item_name", "last_client", "last_device", "last_ip"].iter().map(|k| r[*k].clone()).collect()
        };
        assert_eq!(last(true), vec![json!("i2"), json!("Sintel"), json!("Jellyfin Android TV"), json!("Living Room TV"), json!("192.168.1.23")]);
        assert_eq!(last(false)[4], Value::Null, "an address needs see_network");
    }

    /// The Libraries table names what was played last in each, of the plays the caller may see, as it says when.
    #[test]
    fn a_library_names_what_was_played_last_in_it_of_the_plays_one_may_see() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO libraries(id, name, collection_type, removed, updated_at) VALUES ('tv', 'Shows', 'tvshows', 0, 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, series_name, season_number, episode_number, library_id, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'e1', 'Pilot',  'Episode', 's1', 'The Rookery', 1, 1, 'tv', 100, 700, 600),
               ('live', 'u2', 'bob',   'e2', 'Second', 'Episode', 's1', 'The Rookery', 1, 2, 'tv', 800, 1400, 600),
               ('live', 'u1', 'alice', 'e3', 'Third',  'Episode', 's1', 'The Rookery', 1, 3, 'tv', 300, 900, 600);",
        )
        .unwrap();
        let last = |scope: &Scope| -> Vec<Value> {
            let r = library_rows(&c, scope, None).unwrap().into_iter().next().unwrap();
            ["last_played_at", "last_item_id", "last_item_name", "last_series_name", "last_item_type"].iter().map(|k| r[*k].clone()).collect()
        };
        assert_eq!(last(&everyone().resolve(&c).unwrap()), vec![json!(1400), json!("e2"), json!("Second"), json!("The Rookery"), json!("Episode")]);
        let alice = Scope { user_ids: vec!["u1".into()], perms: crate::auth::Perms { see_everyone: false, ..Default::default() }, ..everyone() };
        assert_eq!(last(&alice.resolve(&c).unwrap())[..3], [json!(900), json!("e3"), json!("Third")], "of her own plays only");
    }

    /// Library statistics: what each library holds, by kind, files removed from Jellyfin left out. Artists are the album
    /// artists its tracks name, since the library read brings no artist items.
    #[test]
    fn a_library_counts_films_seasons_albums_tracks_and_artists() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO libraries(id, name, collection_type, removed, updated_at) VALUES ('films', 'Films', 'movies', 0, 0), ('tv', 'Shows', 'tvshows', 0, 0), ('music', 'Music', 'music', 0, 0);
             INSERT INTO items(id, type, name, library_id, album_artist, removed, updated_at) VALUES
               ('m1', 'Movie', 'Big Buck Bunny', 'films', NULL, 0, 0), ('m2', 'Movie', 'Sintel', 'films', NULL, 0, 0), ('m3', 'Movie', 'Gone', 'films', NULL, 1, 0),
               ('s1', 'Series', 'Rookery', 'tv', NULL, 0, 0), ('s1a', 'Season', 'Season 1', 'tv', NULL, 0, 0), ('s1b', 'Season', 'Season 2', 'tv', NULL, 0, 0),
               ('e1', 'Episode', 'One', 'tv', NULL, 0, 0), ('e2', 'Episode', 'Two', 'tv', NULL, 0, 0), ('e3', 'Episode', 'Three', 'tv', NULL, 0, 0),
               ('a1', 'MusicAlbum', 'First', 'music', 'Alya', 0, 0), ('a2', 'MusicAlbum', 'Second', 'music', 'Brook', 0, 0),
               ('t1', 'Audio', 'Song', 'music', 'Alya', 0, 0), ('t2', 'Audio', 'Tune', 'music', 'Alya', 0, 0), ('t3', 'Audio', 'Air', 'music', 'Brook', 0, 0),
               ('t4', 'Audio', 'Hum', 'music', NULL, 0, 0);",
        )
        .unwrap();
        let scope = everyone().resolve(&c).unwrap();
        let rows = library_rows(&c, &scope, None).unwrap();
        let counts = |id: &str| -> Vec<i64> {
            let r = rows.iter().find(|r| r["id"] == id).unwrap();
            ["movie_count", "series_count", "season_count", "episode_count", "artist_count", "album_count", "track_count"].iter().map(|k| r[*k].as_i64().unwrap_or(-1)).collect()
        };
        assert_eq!(counts("films"), vec![2, 0, 0, 0, 0, 0, 0]);
        assert_eq!(counts("tv"), vec![0, 1, 2, 3, 0, 0, 0]);
        assert_eq!(counts("music"), vec![0, 0, 0, 0, 2, 2, 4]);
    }

    /// Most concurrent streams: besides the peak, the most of each way of playing at once, each its own maximum, and a
    /// play that never said how it played counted in the peak and in none of the three.
    #[test]
    fn the_peak_says_the_most_transcodes_direct_streams_and_direct_plays_at_once() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, play_method, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny',    'Movie', 'DirectPlay',   1790000000, 1790001000, 1000),
               ('live', 'u2', 'bob',   'i2', 'Sintel',            'Movie', 'DirectPlay',   1790000500, 1790001500, 1000),
               ('live', 'u3', 'carol', 'i3', 'Tears of Steel',    'Movie', 'DirectStream', 1790000600, 1790000700, 100),
               ('live', 'u1', 'alice', 'i4', 'Cosmos Laundromat', 'Movie', 'Transcode',    1790002000, 1790003000, 1000),
               ('live', 'u2', 'bob',   'i4', 'Cosmos Laundromat', 'Movie', NULL,           1790002100, 1790002200, 100);",
        )
        .unwrap();
        let scope = everyone().resolve(&c).unwrap();
        let v = concurrency(&c, &scope, &scope.cond()).unwrap();
        let split = |k: &str| v[k].as_i64();
        assert_eq!(
            (split("peak"), split("peak_transcodes"), split("peak_direct_streams"), split("peak_direct_plays")),
            (Some(3), Some(1), Some(1), Some(2))
        );
    }

    /// Most popular: the most people, then the most plays, then the title, so equal rows never trade places.
    #[test]
    fn top_titles_rank_by_distinct_viewers_then_plays_then_title() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny',    'Movie', 100, 700, 600),
               ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny',    'Movie', 800, 1400, 600),
               ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny',    'Movie', 1500, 2100, 600),
               ('live', 'u2', 'bob',   'i3', 'Tears of Steel',    'Movie', 100, 700, 600),
               ('live', 'u1', 'alice', 'i3', 'Tears of Steel',    'Movie', 800, 1400, 600),
               ('live', 'u1', 'alice', 'i2', 'Sintel',            'Movie', 100, 700, 600),
               ('live', 'u2', 'bob',   'i2', 'Sintel',            'Movie', 800, 1400, 600),
               ('live', 'u1', 'alice', 'i4', 'Cosmos Laundromat', 'Movie', 100, 200, 100),
               ('live', 'u2', 'bob',   'i4', 'Cosmos Laundromat', 'Movie', 800, 900, 100),
               ('live', 'u2', 'bob',   'i4', 'Cosmos Laundromat', 'Movie', 1000, 1100, 100);",
        )
        .unwrap();
        let scope = everyone().resolve(&c).unwrap();
        let rows = top(&c, &scope.cond(), "movies", 10, Rank::Viewers).unwrap();
        let brief: Vec<_> = rows.iter().map(|r| (r["name"].as_str().unwrap(), r["users"].as_i64().unwrap(), r["plays"].as_i64().unwrap())).collect();
        assert_eq!(brief, vec![("Cosmos Laundromat", 2, 3), ("Sintel", 2, 2), ("Tears of Steel", 2, 2), ("Big Buck Bunny", 1, 3)]);
        // People have no viewers of their own to count: ranked by the people themselves, the default order stands.
        let people = top(&c, &scope.cond(), "users", 10, Rank::Viewers).unwrap();
        assert_eq!(people.iter().map(|r| r["name"].as_str().unwrap()).collect::<Vec<_>>(), vec!["alice", "bob"]);
        // `sort` reaches SQL only as one of three orders.
        assert_eq!([Rank::asked(Some("users")), Rank::asked(Some("plays")), Rank::asked(Some("users DESC; --")), Rank::asked(None)], [Rank::Viewers, Rank::Plays, Rank::Watch, Rank::Watch]);
        assert_eq!(TOP_SORTS.map(|s| Rank::asked(Some(s))), [Rank::Watch, Rank::Plays, Rank::Viewers], "the words offered are the words read");
    }

    /// Recently watched: plays that went far enough to count as seen on a profile, and no others, counted the same way.
    #[test]
    fn activity_narrowed_to_watched_keeps_the_plays_the_profile_counts_as_seen() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO items(id, type, name, runtime_s, updated_at) VALUES ('i1', 'Movie', 'Big Buck Bunny', 600, 0), ('i2', 'Movie', 'Sintel', 600, 0),
                                                                     ('i3', 'Movie', 'Tears of Steel', NULL, 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, position_s) VALUES
               ('live',      'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 100,  700,  590, 590),
               ('live',      'u1', 'alice', 'i2', 'Sintel',         'Movie', 800,  900,  100, 100),
               ('jellystat', 'u2', 'bob',   'i2', 'Sintel',         'Movie', 1000, 1500, 500, NULL),
               ('live',      'u2', 'bob',   'i3', 'Tears of Steel', 'Movie', 1600, 2200, 600, 600),
               ('live',      'u2', 'bob',   'i1', 'Big Buck Bunny', 'Movie', 2300, 2400, 590, 470);",
        )
        .unwrap();
        let scope = everyone().resolve(&c).unwrap();
        let page = activity_page(&c, &scope, ActivityQuery { watched: Some(1), ..Default::default() }).unwrap();
        // 590 of 600 and an imported 500 of 600 went far enough; 100 of 600, a title with no runtime and a play that
        // stopped at 470 of 600 however long it ran did not.
        let names: Vec<_> = page["rows"].as_array().unwrap().iter().map(|r| (r["user_name"].as_str().unwrap(), r["item_name"].as_str().unwrap())).collect();
        assert_eq!(names, vec![("bob", "Sintel"), ("alice", "Big Buck Bunny")]);
        assert_eq!(page["total"], 2);
        assert_eq!(activity_page(&c, &scope, ActivityQuery::default()).unwrap()["total"], 5, "without it, every play");
    }

    /// A group is joined through anybody in it, so a play's companions and the group's size told somebody who may see only
    /// themselves of people their play never ran alongside. They are told of those it met.
    #[test]
    fn without_see_everyone_a_play_is_told_only_of_companions_it_met() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, group_id) VALUES
               (1, 'live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 1000, 2000, 1000, 1),
               (2, 'live', 'u2', 'bob',   'i1', 'Big Buck Bunny', 'Movie', 1010, 5000, 3990, 1),
               (3, 'live', 'u3', 'carol', 'i1', 'Big Buck Bunny', 'Movie', 3000, 6000, 3000, 1);",
        )
        .unwrap();
        let alice = Scope { user_ids: vec!["u1".into()], perms: crate::auth::Perms { see_everyone: false, ..Default::default() }, ..everyone() };
        let play = play_detail(&c, &alice, 1).unwrap().unwrap();
        assert_eq!(play["watched_with"], json!([{ "user_id": "u2", "user_name": "bob" }]), "carol never met alice's play");
        assert_eq!(play["group_size"], 2);
        assert_eq!(activity_page(&c, &alice, ActivityQuery::default()).unwrap()["rows"][0]["group_size"], 2);
        let all = play_detail(&c, &everyone(), 1).unwrap().unwrap();
        assert_eq!((all["watched_with"].as_array().unwrap().len(), all["group_size"].clone()), (2, json!(3)), "everyone's view is as before");
        let rule = format!(">= {})", crate::groups::MIN_OVERLAP_S);
        assert!(MET_SQL.ends_with(&rule[..rule.len() - 1]) && GROUP_SIZE_MET.contains(&rule), "the SQL meets as grouping does");
        assert!(PLAY_SELECT.contains(GROUP_SIZE_ALL));
    }

    /// A page of plays never reads their transcodes: only one play's detail shows one, and a page of two hundred read and
    /// parsed each, whatever its size, to throw it away.
    #[test]
    fn a_page_of_plays_reads_no_transcode_and_one_play_does() {
        for see_everyone in [true, false] {
            for from in ["visible_playbacks", "trashed_playbacks"] {
                let sql = list_select(see_everyone, from);
                assert!(!sql.contains("transcode"), "{sql}");
                assert!(sql.contains(&format!("FROM {from} p\n")), "{sql}");
            }
            assert!(play_select(see_everyone).contains("p.transcode"));
        }
        let c = conn();
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, play_method, transcode, started_at, ended_at, duration_s)
             VALUES (99, 'live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 'Transcode', '{\"video_codec\":\"h264\",\"reasons\":[]}', 5000, 5600, 600);",
        )
        .unwrap();
        let page = activity_page(&c, &everyone(), ActivityQuery::default()).unwrap();
        assert_eq!(page["rows"][0]["play_method"], "Transcode");
        assert!(page["rows"][0].get("transcode").is_none());
        assert_eq!(play_detail(&c, &everyone(), 99).unwrap().unwrap()["transcode"]["video_codec"], "h264");
    }

    /// One person's row (a profile, `/stats/spans`) reads that person's plays and nobody else's: the outer `WHERE` does not
    /// reach into the grouped subqueries, and on a million plays both grouped every play for one row.
    #[test]
    fn one_persons_row_reads_only_their_plays() {
        let c = conn();
        let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {}", user_rows_sql("", true, 30))).unwrap();
        let unbound = vec![crate::db::rusqlite::types::Value::Null; stmt.parameter_count()];
        let plan: Vec<String> = stmt.query_map(params_from_iter(unbound), |r| r.get::<_, String>(3)).unwrap().map(Result::unwrap).collect();
        assert!(!plan.iter().any(|p| p.starts_with("SCAN playbacks")), "{plan:?}");
        let scope = everyone().resolve(&c).unwrap();
        let all = user_rows(&c, &scope, None).unwrap();
        for row in &all {
            let id = row["id"].as_str().unwrap();
            assert_eq!(user_rows(&c, &scope, Some(id)).unwrap(), vec![row.clone()], "one person's row is their row in the list");
        }
    }

    /// A library removed from Jellyfin stays listed while it has history; that it had any was read from everybody's
    /// plays, so somebody who may see only themselves was told of a library only other people had played from.
    #[test]
    fn a_removed_library_is_listed_to_who_sees_only_themselves_by_their_own_plays() {
        let c = conn();
        c.execute_batch(
            "INSERT INTO libraries(id, name, collection_type, removed, updated_at) VALUES ('l1', 'Films', 'movies', 1, 0), ('l2', 'Home videos', 'homevideos', 1, 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, library_id, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'f1', 'Big Buck Bunny', 'Movie', 'l1', 100, 700, 600), ('live', 'u2', 'bob', 'v1', 'Holiday', 'Video', 'l2', 800, 1100, 300);",
        )
        .unwrap();
        let names = |scope: &Scope| -> Vec<String> { library_rows(&c, scope, None).unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect() };
        let alice = Scope { user_ids: vec!["u1".into()], perms: crate::auth::Perms { see_everyone: false, ..Default::default() }, ..everyone() };
        assert_eq!(names(&alice), ["Films"], "bob's plays told alice of a library she never played from");
        assert_eq!(names(&everyone()).len(), 2);
    }

    /// One library's row reads only that library's titles and plays: its page counted every library's and kept one.
    #[test]
    fn one_librarys_row_reads_only_its_own() {
        let c = conn();
        // Whoever asks: somebody kept to some libraries, with titles hidden from them, reads by the same index.
        c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at, access_all, access_libraries, access_hides, visible_for) VALUES ('kid', 'kid', 0, 0, 0, '[\"l1\"]', 'r', 'r');").unwrap();
        for access in [crate::access::Access::everything(), crate::access::Access::of(&c, "kid", false).unwrap()] {
            let sql = library_rows_sql("", true, false).replace("{SEEN_TITLES}", &access.items_sql("items").0).replace("{SEEN_LIBRARIES}", &access.libraries_sql("l").0);
            let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let unbound = vec![crate::db::rusqlite::types::Value::Null; stmt.parameter_count()];
            let plan: Vec<String> = stmt.query_map(params_from_iter(unbound), |r| r.get::<_, String>(3)).unwrap().map(Result::unwrap).collect();
            assert!(plan.iter().any(|p| p.contains("idx_items_library (library_id=?)")), "{plan:?}");
        }
        c.execute_batch(
            "INSERT INTO libraries(id, name, collection_type, updated_at) VALUES ('l1', 'Films', 'movies', 0), ('l2', 'Shows', 'tvshows', 0);
             INSERT INTO items(id, type, name, library_id, size_bytes, removed, updated_at) VALUES ('f1', 'Movie', 'Big Buck Bunny', 'l1', 100, 0, 0), ('s1', 'Series', 'Rookery', 'l2', 50, 0, 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, library_id, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'f1', 'Big Buck Bunny', 'Movie', 'l1', 100, 700, 600), ('live', 'u2', 'bob', 'e1', 'Pilot', 'Episode', 'l2', 800, 1100, 300);",
        )
        .unwrap();
        let scope = everyone().resolve(&c).unwrap();
        let all = library_rows(&c, &scope, None).unwrap();
        assert_eq!(all.len(), 2);
        for row in &all {
            let id = row["id"].as_str().unwrap();
            assert_eq!(library_rows(&c, &scope, Some(id)).unwrap(), vec![row.clone()], "one library's row is its row in the list");
        }
    }

    /// A person's last play is one their History shows: a few seconds under the minimum play length are not a play
    /// anywhere else, and the row named that blip, the app and the address it came from.
    #[test]
    fn a_persons_last_play_is_one_long_enough_to_count() {
        let c = conn();
        c.execute_batch(
            "INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u9', 'carol', 0, 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, client) VALUES
               ('live', 'u9', 'carol', 'i1', 'Big Buck Bunny', 'Movie', 100, 700, 600, 'Web'),
               ('live', 'u9', 'carol', 'i2', 'Sintel', 'Movie', 900, 905, 5, 'Android')",
        )
        .unwrap();
        let scope = Scope { min_play_s: 30, ..everyone() }.resolve(&c).unwrap();
        for row in [user_rows(&c, &scope, None).unwrap().into_iter().find(|r| r["id"] == "u9").unwrap(), user_rows(&c, &scope, Some("u9")).unwrap().remove(0)] {
            assert_eq!((row["last_item_id"].clone(), row["last_client"].clone(), row["last_played_at"].clone()), (json!("i1"), json!("Web"), json!(700)), "{row}");
        }
    }

    /// Activity's counts read the library only for the one filter that needs a runtime: SQLite keeps a LEFT JOIN nobody
    /// reads, and on a million plays it made every page's count seven times slower.
    #[test]
    fn activity_counts_look_up_titles_only_when_watched_asks_for_their_runtime() {
        let c = conn();
        let plan = |sql: &str| -> String {
            c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap().query_map([], |r| r.get::<_, String>(3)).unwrap().map(Result::unwrap).collect::<Vec<_>>().join(" | ")
        };
        let plain = plan(&activity_count_sql("visible_playbacks", "", false));
        assert!(!plain.contains(" i "), "{plain}");
        let watched = plan(&activity_count_sql("visible_playbacks", &format!("WHERE {PLAY_FRAC} >= 0.8"), true));
        assert!(watched.contains(" i "), "{watched}");
    }

    /// Activity shows somebody under the name they have now, so it finds them by it: their plays keep the name they had.
    #[test]
    fn activity_finds_a_renamed_person_by_the_name_it_shows() {
        let c = conn();
        with_plays(&c);
        c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alexandra', 0, 1), ('u2', 'bob', 0, 1);").unwrap();
        let find = |q: &str| activity_page(&c, &everyone(), ActivityQuery { q: Some(q.into()), ..Default::default() }).unwrap();
        let page = find("alexandra sintel");
        assert_eq!((page["total"].as_i64(), page["rows"].as_array().unwrap().len()), (Some(3), 3), "every word, the person's among them");
        assert_eq!(page["rows"][0]["user_name"], "alexandra");
        assert_eq!(find("alice sintel")["total"], 3, "and by the name they had then");
        assert_eq!(find("nobody")["total"], 0);
    }

    /// Jellyfin keeps a favourite in the same row as the played flag, and one that was never played stood in the list of
    /// people who had.
    #[test]
    fn a_favourite_alone_is_not_played() {
        let c = conn();
        c.execute_batch(
            "INSERT INTO items(id, type, name, series_id, updated_at) VALUES ('s1', 'Series', 'Low Orbit', NULL, 1), ('e1', 'Episode', 'One', 's1', 1);
             INSERT INTO users(id, name, is_admin, updated_at) VALUES ('ann', 'ann', 0, 1), ('ben', 'ben', 0, 1), ('cat', 'cat', 0, 1);
             INSERT INTO user_items(user_id, item_id, played, play_count, is_favorite, last_played_at) VALUES
               ('ann', 'film', 0, 0, 1, NULL), ('ben', 'film', 1, 1, 0, 50),
               ('ann', 's1', 0, 0, 1, NULL), ('ben', 's1', 0, 0, 1, NULL), ('ben', 'e1', 1, 1, 0, 60), ('cat', 'e1', 0, 0, 0, 70);",
        )
        .unwrap();
        let said = |id: &str, only: Option<&str>| -> Vec<(String, bool)> {
            played_by(&c, id, only).unwrap().iter().map(|r| (r["user_name"].as_str().unwrap().to_string(), r["is_favorite"].as_bool().unwrap())).collect()
        };
        assert_eq!(said("film", None), [("ben".to_string(), false)]);
        assert_eq!(said("s1", None), [("ben".to_string(), true)], "an episode played, and the show itself a favourite: the heart beside his name");
        assert_eq!(said("film", Some("ann")), []);
        assert_eq!(said("film", Some("ben")).len(), 1);
    }

    /// A device id is `see_network`'s, like an address: on the user page as everywhere else.
    #[test]
    fn a_user_page_names_devices_but_gives_their_ids_only_with_see_network() {
        let c = conn();
        c.execute("UPDATE playbacks SET device_id = 'dev-1', device_name = 'Living room TV'", []).unwrap();
        let scope = everyone().resolve(&c).unwrap();
        let without = user_devices(&c, &scope.cond(), false).unwrap();
        assert!(!without.is_empty() && without.iter().all(|d| d["device_id"].is_null() && d["device_name"] == "Living room TV"), "{without:?}");
        let with = user_devices(&c, &scope.cond(), true).unwrap();
        assert_eq!(with[0]["device_id"], "dev-1");
    }

    #[test]
    fn genres_count_each_play_under_every_genre_of_its_title() {
        let c = conn();
        c.execute_batch(
            "DELETE FROM playbacks;
             INSERT INTO items(id, type, name, genres, updated_at) VALUES
               ('show', 'Series', 'Test Show', '[\"Drama\",\"Crime\"]', 0), ('film', 'Movie', 'Sintel', '[\"Animation\"]', 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s) VALUES
               -- an episode counts under its show's genres
               ('live', 'u1', 'alice', 'e1', 'Pilot', 'Episode', 'show', 1, 2, 100),
               ('live', 'u1', 'alice', 'e2', 'Two',   'Episode', 'show', 3, 4, 300),
               ('live', 'u2', 'bob',   'film', 'Sintel', 'Movie', NULL, 5, 6, 500),
               -- a title the library does not know has no genre to count under
               ('live', 'u2', 'bob',   'gone', 'Lost', 'Movie', NULL, 7, 8, 900);",
        )
        .unwrap();
        let scope = everyone();
        let got: Vec<(String, i64, i64)> = genre_buckets(&c, &scope.cond()).unwrap().iter()
            .map(|b| (b["name"].as_str().unwrap().to_string(), b["plays"].as_i64().unwrap(), b["watch_s"].as_i64().unwrap())).collect();
        assert_eq!(got, [("Animation".into(), 1, 500), ("Crime".into(), 2, 400), ("Drama".into(), 2, 400)]);
    }

    /// A title can hold a genre list of any length until the next library read. Only so many of one title count, and what
    /// is past the twelve shown is folded in SQL: every distinct one was a row in memory here, gigabytes of them.
    #[test]
    fn a_title_with_a_thousand_genres_counts_for_a_few_and_the_rest_are_one_row() {
        let c = conn();
        c.execute_batch(
            "DELETE FROM playbacks;
             INSERT INTO items(id, type, name, genres, updated_at) VALUES
               ('long', 'Movie', 'Long list', (WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 999) SELECT json_group_array(printf('Genre %04d', i)) FROM n), 0),
               ('film', 'Movie', 'Sintel', '[\"Animation\",7,null,[\"x\"]]', 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'long', 'Long list', 'Movie', 1, 2, 10),
               ('live', 'u1', 'alice', 'film', 'Sintel', 'Movie', 3, 4, 400), ('live', 'u1', 'alice', 'film', 'Sintel', 'Movie', 5, 6, 400);",
        )
        .unwrap();
        let got = genre_buckets(&c, &everyone().cond()).unwrap();
        assert_eq!(got.len(), 13);
        assert_eq!(got[0], json!({ "name": "Animation", "plays": 2, "watch_s": 800 }), "and only text is a genre");
        assert_eq!(got[1], json!({ "name": "Other", "plays": 21, "watch_s": 210 }), "32 of them, eleven by name");
        assert_eq!(got[2], json!({ "name": "Genre 0000", "plays": 1, "watch_s": 10 }));
    }

    /// A bucket is called twice: by SQLite, for the plays in it, and in Rust, for the gap-free series they are laid on.
    /// Where the two differ, a week's plays land beside their week.
    #[test]
    fn a_bucket_is_called_the_same_by_the_query_and_by_the_series() {
        let c = Connection::open_in_memory().unwrap();
        for bucket in [Bucket::Day, Bucket::Week, Bucket::Month] {
            // Four months of moments, three days and an hour apart: every weekday, and the turn of a month and of a year.
            for at in (0..40).map(|k| 1_790_000_000 + k * (3 * 86_400 + 3_601)) {
                let said: String = c.query_row(&bucket.moment_sql(), [at], |r| r.get(0)).unwrap();
                let day: String = c.query_row("SELECT date(?1, 'unixepoch', 'localtime')", [at], |r| r.get(0)).unwrap();
                assert_eq!(said, bucket.key(bucket.first_day(dates::day(&day).unwrap())), "{bucket:?} of {at}");
            }
            assert!(bucket.column_sql().contains("p.started_at") && bucket.moment_sql().contains("?1"));
        }
        assert_eq!(json!([Bucket::Day, Bucket::Week, Bucket::Month]), json!(["day", "week", "month"]));
        assert_eq!(dates::day("2026-12-16").map(|d| Bucket::Week.first_day(d).to_string()).as_deref(), Some("2026-12-14"), "a Wednesday's week is its Monday's");
    }

    #[test]
    fn a_local_day_is_looked_up_once_a_quarter_hour_at_most() {
        // concurrency() asked SQLite for the local day of every play's start: a million lookups on a million plays.
        let asked = std::cell::Cell::new(0);
        let mut days = LocalDays::new(|at| {
            asked.set(asked.get() + 1);
            Ok(format!("day {}", at / 86_400))
        });
        let seen: Vec<String> = [0, 10, 899, 900, 901, 1799, 86_400, 86_401].into_iter().map(|at| days.of(at).unwrap().to_string()).collect();
        assert_eq!(seen, ["day 0", "day 0", "day 0", "day 0", "day 0", "day 0", "day 1", "day 1"]);
        assert_eq!(asked.get(), 3, "three quarter hours: 0–899, 900–1799, and the one starting at 86,400");
    }

    #[test]
    fn bucket_width_keeps_a_curve_to_sixty_points_or_fewer() {
        assert_eq!(bucket_width(1500), 30);
        assert_eq!(bucket_width(1800), 30);
        assert_eq!(bucket_width(2700), 60);
        assert_eq!(bucket_width(7200), 120);
        assert_eq!(bucket_width(10800), 300);
        assert_eq!(bucket_width(60), 30);
        assert_eq!(bucket_width(0), 30);
        for rt in [1, 1500, 7020, 7200, 20000, 100000] {
            assert!((rt as f64 / bucket_width(rt) as f64).ceil() as i64 <= 60, "{rt}");
        }
    }

    #[test]
    fn the_curve_starts_at_everyone_and_never_rises() {
        let curve = retention_curve(&[7200, 7200, 240, 3600], 7200, 120);
        assert_eq!(curve.len(), 61, "one point per bucket edge, both ends included");
        assert_eq!(curve[0], 1.0);
        assert_eq!(curve[2], 1.0, "at four minutes everyone is still there");
        assert_eq!(curve[3], 0.75, "the one that stopped at four minutes is gone by six");
        assert_eq!(curve[30], 0.75);
        assert_eq!(curve[31], 0.5);
        assert_eq!(curve[60], 0.5, "two of four reached the end");
        assert!(curve.windows(2).all(|w| w[1] <= w[0]));
    }

    #[test]
    fn a_stop_beyond_the_runtime_or_before_the_start_stays_on_the_axis() {
        // A file replaced by a shorter one leaves old stops past the end: they count as finished.
        let curve = retention_curve(&[9999, 10], 7200, 120);
        assert_eq!(curve[60], 0.5);
        // A play shorter than one bucket is there at the start and gone at the first edge.
        assert_eq!(curve[0], 1.0);
        assert_eq!(curve[1], 0.5);
        // A runtime that is not a whole number of buckets still ends at the runtime.
        assert_eq!(retention_curve(&[7020, 7000], 7020, 120).len(), 60, "59 buckets and both ends");
        assert_eq!(retention_curve(&[7020, 7000], 7020, 120)[59], 0.5);
        assert_eq!(retention_curve(&[], 7200, 120), vec![0.0; 61].iter().map(|_| 0.0).collect::<Vec<f64>>());
    }

    #[test]
    fn histogram_puts_a_position_in_its_bucket_and_the_end_in_the_last_one() {
        let h = histogram(&[0, 119, 120, 7200, 7300, -5], 7200, 120);
        assert_eq!(h.len(), 60);
        assert_eq!(h[0], 3, "0, 119 and a negative all belong to the first bucket");
        assert_eq!(h[1], 1);
        assert_eq!(h[59], 2, "the end and anything past it belong to the last bucket");
        assert_eq!(h.iter().sum::<i64>(), 6);
    }

    fn with_plays(c: &Connection) {
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, position_s, runtime_s) VALUES
               -- FinStats saw this one: it stopped at ten minutes after fifty minutes of playing (a resume)
               (10, 'live',         'u1', 'alice', 'i9', 'Sintel', 'Movie', 1000, 4000, 3000, 600, 6000),
               -- imported: only how long it ran is known, so it is taken to have stopped at fifty minutes
               (11, 'jellystat',    'u1', 'alice', 'i9', 'Sintel', 'Movie', 5000, 8000, 3000, NULL, 6000),
               (12, 'streamystats', 'u1', 'alice', 'i9', 'Sintel', 'Movie', 9000, 15000, 6000, NULL, 6000),
               (13, 'jellystat',    'u2', 'bob',   'i9', 'Sintel', 'Movie', 9000, 15000, 6000, NULL, 6000);",
        )
        .unwrap();
    }

    #[test]
    fn an_imported_play_stops_where_its_time_watched_ends_and_a_live_one_where_it_stopped() {
        let c = conn();
        with_plays(&c);
        let cond = everyone().cond().with("p.item_id = ?", "i9".to_string());
        let ins = item_insights(&c, &cond, Some(6000)).unwrap();
        assert_eq!(ins["plays"], 4);
        assert_eq!((ins["measured"].as_i64(), ins["estimated"].as_i64()), (Some(1), Some(3)), "said apart, never mixed silently");
        assert_eq!((ins["bucket_s"].as_i64(), ins["runtime_s"].as_i64()), (Some(120), Some(6000)), "the axis the curve is drawn on travels with it");
        let curve = ins["curve"].as_array().unwrap();
        assert_eq!(curve.len(), 51);
        assert_eq!(curve[5], 1.0, "at ten minutes all four are still going");
        assert_eq!(curve[6], 0.75, "the live play stopped at ten minutes, whatever it had watched");
        assert_eq!(curve[25], 0.75, "at fifty minutes the imported one is still counted");
        assert_eq!(curve[26], 0.5);
        assert_eq!(curve[50], 0.5, "two reached the end");
    }

    /// An episode Jellyfin hides from somebody (a rating of its own, a tag) is not on its show's page for them, as it is
    /// not on the shelf: neither its name and id nor its part in the show's languages and size.
    #[test]
    fn a_show_is_told_by_the_episodes_jellyfin_lists_for_them() {
        let mut c = conn();
        c.execute_batch(
            r#"INSERT INTO items(id, library_id, type, name, series_id, season_id, parent_index_number, index_number, size_bytes, audio_languages, updated_at) VALUES
                 ('1:s1', '1:l', 'Series', 'Low Orbit', NULL, NULL, NULL, NULL, NULL, NULL, 1),
                 ('1:e1', '1:l', 'Episode', 'One', '1:s1', '1:sn', 1, 1, 100, '["eng"]', 1), ('1:e2', '1:l', 'Episode', 'Two', '1:s1', '1:sn', 1, 2, 10, '["eng","nor"]', 1);
               INSERT INTO users(id, name, is_admin, updated_at) VALUES ('kid', 'kid', 0, 0);"#,
        )
        .unwrap();
        crate::access::store(&c, "kid", &crate::access::Policy { all: true, libraries: vec![], hides: Some("r".into()) }).unwrap();
        crate::access::store_visible(&mut c, "kid", "r", &["s1".into(), "e1".into()]).unwrap();
        let kid = crate::access::Access::of(&c, "kid", false).unwrap();
        let cond = everyone().cond().with("p.series_id = ?", "1:s1".to_string());
        let names = |access: &crate::access::Access| -> Vec<String> {
            series_seasons(&c, &cond, access, "1:s1", false).unwrap().iter().flat_map(|s| s["episodes"].as_array().unwrap().clone()).map(|e| e["name"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(names(&crate::access::Access::everything()), ["One", "Two"]);
        assert_eq!(names(&kid), ["One"]);
        assert_eq!(language_coverage(&c, "Series", "1:s1", &kid).unwrap(), Some(json!({ "episodes": 1, "audio": [{ "code": "eng", "episodes": 1 }], "subtitles": [] })));
        assert_eq!(language_coverage(&c, "Season", "1:sn", &kid).unwrap().unwrap()["episodes"], 1);
        assert_eq!(library_make_up(&c, &["1:l".into()], None, &kid).unwrap()["largest"][0]["size_bytes"], 100, "nor does the show weigh what they cannot see");
    }

    /// A Streamystats play keeps where it stopped when the row also has its runtime, and the activity list, the
    /// profile and the completion chart all stop it there; the curve and an episode's "finished" stopped it at its
    /// length instead, so one play was two different plays depending on the page.
    #[test]
    fn a_play_that_kept_where_it_stopped_stops_there_on_every_page() {
        let c = conn();
        c.execute_batch(
            "INSERT INTO items(id, type, name, series_id, parent_index_number, index_number, runtime_s, updated_at) VALUES
               ('s1', 'Series', 'Sintel: the show', NULL, NULL, NULL, NULL, 1), ('e1', 'Episode', 'One', 's1', 1, 1, 6000, 1);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s, position_s, runtime_s) VALUES
               ('streamystats', 'u1', 'alice', 'e1', 'One', 'Episode', 's1', 1000, 7000, 6000, 1200, 6000),
               ('live',         'u2', 'bob',   'e1', 'One', 'Episode', 's1', 1000, 7000, 6000, 6000, 6000),
               ('jellystat',    'u3', 'cat',   'e1', 'One', 'Episode', 's1', 1000, 7000, 6000, NULL, 6000);",
        )
        .unwrap();
        let ins = item_insights(&c, &everyone().cond().with("p.item_id = ?", "e1".to_string()), Some(6000)).unwrap();
        assert_eq!((ins["measured"].as_i64(), ins["estimated"].as_i64()), (Some(2), Some(1)), "a kept position is a measured stop");
        assert_eq!(ins["curve"][11], json!(0.667), "and the curve loses alice at twenty minutes");
        let seasons = series_seasons(&c, &everyone().cond().with("p.series_id = ?", "s1".to_string()), &crate::access::Access::everything(), "s1", false).unwrap();
        assert_eq!(seasons[0]["episodes"][0]["finished"], 2, "bob, and cat's imported length; not alice, who stopped at twenty minutes");
    }

    #[test]
    fn only_a_seek_that_went_backwards_is_a_rewind() {
        let c = conn();
        with_plays(&c);
        c.execute_batch(
            "INSERT INTO playback_events(playback_id, at, kind, position_s, from_s, detail) VALUES
               (10, 1100, 'seek', 1265, 1400, '23:20 → 21:05'),   -- back: a rewind, landing at 21:05
               (10, 1200, 'seek', 900, 100, '1:40 → 15:00'),      -- forward: a skip, not a rewind
               (10, 1300, 'seek', 500, NULL, 'garbled'),          -- no origin known: says nothing
               (10, 1400, 'pause', 1300, NULL, NULL);",
        )
        .unwrap();
        let ins = item_insights(&c, &everyone().cond().with("p.item_id = ?", "i9".to_string()), Some(6000)).unwrap();
        let rewinds = ins["rewinds"].as_array().unwrap();
        assert_eq!(rewinds.len(), 50, "one count per bucket, on the curve's grid");
        assert_eq!(rewinds.iter().map(|v| v.as_i64().unwrap()).sum::<i64>(), 1);
        assert_eq!(rewinds[1265 / 120], 1, "counted where it landed");
    }

    #[test]
    fn a_subtitle_turned_off_is_not_turned_on_and_only_the_first_change_counts() {
        let c = conn();
        with_plays(&c);
        c.execute_batch(
            "INSERT INTO playback_events(playback_id, at, kind, position_s, from_s, detail) VALUES
               (10, 1100, 'subtitle', 150, NULL, 'eng (subrip)'),  -- on at 2:30, then off again: one switch-on
               (10, 1200, 'subtitle', 900, NULL, 'Off'),
               (11, 5100, 'subtitle', 200, NULL, 'Off'),           -- only ever turned off: none
               (12, 9100, 'subtitle', 100, NULL, 'nor (subrip)'),  -- a language change later is not a second switch-on
               (12, 9200, 'subtitle', 400, NULL, 'eng (subrip)');",
        )
        .unwrap();
        let ins = item_insights(&c, &everyone().cond().with("p.item_id = ?", "i9".to_string()), Some(6000)).unwrap();
        let subs = ins["subtitles"].as_array().unwrap();
        assert_eq!(subs.len(), 50);
        assert_eq!(subs.iter().map(|v| v.as_i64().unwrap()).sum::<i64>(), 2);
        assert_eq!((&subs[150 / 120], &subs[100 / 120]), (&json!(1), &json!(1)), "one in each of the first two buckets");
    }

    #[test]
    fn a_show_says_how_many_people_started_each_episode_and_how_many_finished() {
        // "Everyone quits episode three" is people who never press play on episode four: a fact
        // between episodes, so each episode counts who started it, and how many of its plays finished.
        let c = conn();
        c.execute_batch(
            "INSERT INTO items(id, type, name, series_id, parent_index_number, index_number, runtime_s, updated_at) VALUES
               ('s1', 'Series', 'Sintel: the show', NULL, NULL, NULL, NULL, 1),
               ('e1', 'Episode', 'One', 's1', 1, 1, 1200, 1), ('e2', 'Episode', 'Two', 's1', 1, 2, 1200, 1), ('e3', 'Episode', 'Three', 's1', 1, 3, 1200, 1);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s, position_s, runtime_s) VALUES
               ('live',      'u1', 'alice', 'e1', 'One', 'Episode', 's1', 100, 1300, 1200, 1200, 1200),
               ('jellystat', 'u2', 'bob',   'e1', 'One', 'Episode', 's1', 100, 1250, 1150, NULL, 1200),
               ('live',      'u3', 'cat',   'e1', 'One', 'Episode', 's1', 100, 1300, 1200, 1100, 1200),
               ('live',      'u1', 'alice', 'e2', 'Two', 'Episode', 's1', 2000, 3200, 1200, 1200, 1200),
               ('live',      'u2', 'bob',   'e2', 'Two', 'Episode', 's1', 2000, 2600, 600, 600, 1200),
               ('live',      'u3', 'cat',   'e2', 'Two', 'Episode', 's1', 2000, 2100, 100, 100, 1200),
               ('live',      'u3', 'cat',   'e2', 'Two', 'Episode', 's1', 2200, 2300, 100, 100, 1200),
               ('live',      'u1', 'alice', 'e3', 'Three', 'Episode', 's1', 4000, 4100, 100, 100, 1200);",
        )
        .unwrap();
        let cond = everyone().cond().with("p.series_id = ?", "s1".to_string());
        let seasons = series_seasons(&c, &cond, &crate::access::Access::everything(), "s1", false).unwrap();
        let eps = seasons[0]["episodes"].as_array().unwrap();
        let col = |k: &str| eps.iter().map(|e| e[k].as_i64().unwrap()).collect::<Vec<_>>();
        assert_eq!(col("plays"), [3, 4, 1]);
        assert_eq!(col("users"), [3, 3, 1], "cat's two tries at episode two are one viewer");
        assert_eq!(col("finished"), [3, 1, 0], "bob's imported play ran 1150 of 1200 s: finished");
    }

    fn with_files(c: &Connection) {
        // A broken file: three tries by two people on two apps, none past thirty seconds, and one try
        // still going. A control that somebody once got 45 s into. Both films.
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, position_s, runtime_s, client, active) VALUES
               (20, 'live', 'u1', 'alice', 'i7', 'Broken Reel', 'Movie', 1000, 1008, 8, 8, 5400, 'Jellyfin Web', 0),
               (21, 'live', 'u2', 'bob',   'i7', 'Broken Reel', 'Movie', 2000, 2012, 12, 12, 5400, 'Kodi', 0),
               (22, 'live', 'u2', 'bob',   'i7', 'Broken Reel', 'Movie', 3000, 3005, 5, 5, 5400, 'Kodi', 0),
               (23, 'live', 'u1', 'alice', 'i7', 'Broken Reel', 'Movie', 4000, 4003, 3, 3, 5400, 'Kodi', 1),
               (24, 'live', 'u1', 'alice', 'i8', 'Fine Reel', 'Movie', 1000, 1008, 8, 8, 5400, 'Kodi', 0),
               (25, 'live', 'u2', 'bob',   'i8', 'Fine Reel', 'Movie', 2000, 2045, 45, 45, 5400, 'Kodi', 0),
               (26, 'live', 'u2', 'bob',   'i8', 'Fine Reel', 'Movie', 3000, 3005, 5, 5, 5400, 'Kodi', 0);",
        )
        .unwrap();
    }

    #[test]
    fn the_file_lists_are_empty_for_somebody_who_may_only_see_themselves() {
        let c = conn();
        with_files(&c);
        let mine = Scope { user_ids: vec!["u1".into()], perms: crate::auth::Perms { see_everyone: false, ..Default::default() }, ..everyone() };
        let out = file_signals_for(&c, &mine).unwrap();
        for key in ["broken", "rewound", "subtitled"] {
            assert_eq!(out[key], json!([]), "{key}: a list of files built from one person's own plays is noise, and names other people's viewing");
        }
    }

    #[test]
    fn a_file_nobody_gets_thirty_seconds_into_is_listed_with_who_tried_it() {
        let c = conn();
        with_files(&c);
        let out = file_signals_for(&c, &everyone()).unwrap();
        let broken = out["broken"].as_array().unwrap();
        assert_eq!(broken.len(), 1, "the control was got 45 s into once: {broken:?}");
        let b = &broken[0];
        assert_eq!((b["id"].as_str(), b["name"].as_str(), b["type"].as_str()), (Some("i7"), Some("Broken Reel"), Some("Movie")));
        assert_eq!((b["plays"].as_i64(), b["users"].as_i64(), b["longest_s"].as_i64(), b["last_tried_at"].as_i64()), (Some(3), Some(2), Some(12), Some(3000)), "the try still going is not counted");
        let mut clients: Vec<&str> = b["clients"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        clients.sort();
        assert_eq!(clients, ["Jellyfin Web", "Kodi"]);
    }

    #[test]
    fn the_broken_file_list_ignores_the_minimum_play_length() {
        // The minimum play length is exactly what a broken file never reaches.
        let c = conn();
        with_files(&c);
        let strict = Scope { min_play_s: 60, ..everyone() };
        assert_eq!(file_signals_for(&c, &strict).unwrap()["broken"].as_array().unwrap().len(), 1);
    }

    fn with_rewinds(c: &Connection) {
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, position_s, runtime_s) VALUES
               (30, 'live', 'u1', 'alice', 'x', 'Mumbled', 'Movie', 1000, 6000, 5000, 5000, 5400),
               (31, 'live', 'u2', 'bob',   'x', 'Mumbled', 'Movie', 1000, 6000, 5000, 5000, 5400),
               (32, 'live', 'u1', 'alice', 'y', 'Clear', 'Movie', 1000, 6000, 5000, 5000, 5400),
               (33, 'live', 'u2', 'bob',   'y', 'Clear', 'Movie', 1000, 6000, 5000, 5000, 5400),
               (34, 'live', 'u3', 'cat',   'y', 'Clear', 'Movie', 1000, 6000, 5000, 5000, 5400),
               (35, 'live', 'u1', 'alice', 'z', 'Quiet', 'Movie', 1000, 6000, 5000, 5000, 5400),
               (36, 'live', 'u2', 'bob',   'z', 'Quiet', 'Movie', 1000, 6000, 5000, 5000, 5400);
             INSERT INTO playback_events(playback_id, at, kind, position_s, from_s, detail) VALUES
               (30, 1100, 'seek', 1260, 1400, '23:20 → 21:00'), (30, 1200, 'seek', 1290, 1420, '23:40 → 21:30'),
               (31, 1100, 'seek', 1270, 1400, '23:20 → 21:10'), (31, 1200, 'seek', 1280, 1400, '23:20 → 21:20'),
               (31, 1300, 'seek', 4000, 1500, '25:00 → 66:40'),
               (32, 1100, 'seek', 100, 400, '6:40 → 1:40'), (33, 1100, 'seek', 100, 400, '6:40 → 1:40'), (34, 1100, 'seek', 3000, 3200, '53:20 → 50:00'),
               (35, 1100, 'seek', 100, 400, '6:40 → 1:40'), (36, 1100, 'seek', 100, 400, '6:40 → 1:40');",
        )
        .unwrap();
    }

    #[test]
    fn most_rewound_ranks_by_rewinds_per_play_and_names_the_hot_spot() {
        let c = conn();
        with_rewinds(&c);
        let out = file_signals_for(&c, &everyone()).unwrap();
        let rows = out["rewound"].as_array().unwrap();
        let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Mumbled", "Clear"], "two rewinds are not a pattern; the skip ahead is not a rewind");
        assert_eq!((rows[0]["plays"].as_i64(), rows[0]["rewinds"].as_i64(), rows[0]["per_play"].as_f64(), rows[0]["hot_s"].as_i64()), (Some(2), Some(4), Some(2.0), Some(1260)));
        assert_eq!((rows[1]["rewinds"].as_i64(), rows[1]["per_play"].as_f64()), (Some(3), Some(1.0)));
    }

    #[test]
    fn subtitles_switched_on_counts_the_first_ten_minutes_only() {
        let c = conn();
        with_rewinds(&c);
        c.execute_batch(
            "INSERT INTO playback_events(playback_id, at, kind, position_s, from_s, detail) VALUES
               (32, 1150, 'subtitle', 200, NULL, 'eng (subrip)'), (33, 1150, 'subtitle', 500, NULL, 'eng (subrip)'), (34, 1150, 'subtitle', 900, NULL, 'eng (subrip)'),
               (30, 1150, 'subtitle', 100, NULL, 'Off');",
        )
        .unwrap();
        let out = file_signals_for(&c, &everyone()).unwrap();
        let rows = out["subtitled"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!((rows[0]["name"].as_str(), rows[0]["plays"].as_i64(), rows[0]["switched_on"].as_i64(), rows[0]["share"].as_f64(), rows[0]["typical_s"].as_i64()),
                   (Some("Clear"), Some(3), Some(2), Some(0.67), Some(350)));
    }

    /// The hot spot is of the plays the list counts: with the page narrowed to some people (or a week), a
    /// minute somebody else rewound years ago is not where these people lost the thread.
    #[test]
    fn the_hot_spot_follows_the_same_filters_as_the_counts() {
        let c = conn();
        with_rewinds(&c);
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, position_s, runtime_s) VALUES
               (37, 'live', 'u3', 'cat', 'x', 'Mumbled', 'Movie', 1000, 6000, 5000, 5000, 5400);
             INSERT INTO playback_events(playback_id, at, kind, position_s, from_s, detail) VALUES
               (37, 1100, 'seek', 3600, 3700, ''), (37, 1200, 'seek', 3610, 3700, ''), (37, 1300, 'seek', 3620, 3700, ''), (37, 1400, 'seek', 3630, 3700, ''), (37, 1500, 'seek', 3640, 3700, '');",
        )
        .unwrap();
        let two = Scope { user_ids: vec!["u1".into(), "u2".into()], ..everyone() };
        let out = file_signals_for(&c, &two.resolve(&c).unwrap()).unwrap();
        let mumbled = out["rewound"].as_array().unwrap().iter().find(|r| r["name"] == "Mumbled").cloned().unwrap();
        assert_eq!((mumbled["rewinds"].as_i64(), mumbled["hot_s"].as_i64()), (Some(4), Some(1260)), "{mumbled}");
    }

    #[test]
    fn the_rewind_list_reads_seeks_through_the_kind_index_rather_than_every_event() {
        // Events are the biggest table on a long history and seeks a small part of it.
        let c = conn();
        let plan: Vec<String> = c
            .prepare(&format!("EXPLAIN QUERY PLAN {}", rewound_sql("")))
            .unwrap()
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(plan.iter().any(|p| p.contains("idx_pbe_kind")), "{plan:?}");
        assert!(!plan.iter().any(|p| p.contains("SCAN playback_events")), "{plan:?}");
    }

    #[test]
    fn fewer_than_three_plays_or_no_runtime_means_no_curve_at_all() {
        let c = conn();
        // Three plays of i1 from `conn()`, but nothing knows how long it is.
        let cond = everyone().cond().with("p.item_id = ?", "i1".to_string());
        assert!(item_insights(&c, &cond, None).unwrap().is_null(), "no runtime, no axis");
        assert!(item_insights(&c, &cond, Some(0)).unwrap().is_null());
        // The runtime the plays carry will do when the item has none.
        c.execute_batch("UPDATE playbacks SET runtime_s = 600 WHERE id = 1").unwrap();
        assert_eq!(item_insights(&c, &cond, None).unwrap()["plays"], 3);
        c.execute_batch("DELETE FROM playbacks WHERE id = 1").unwrap();
        assert!(item_insights(&c, &cond, Some(600)).unwrap().is_null(), "two plays are an anecdote");
    }

    #[test]
    fn a_viewer_without_see_everyone_gets_a_curve_of_their_own_plays_only() {
        let c = conn();
        with_plays(&c);
        let mine = Scope { user_ids: vec!["u1".into()], perms: crate::auth::Perms { see_everyone: false, ..Default::default() }, ..everyone() };
        let ins = item_insights(&c, &mine.cond().with("p.item_id = ?", "i9".to_string()), Some(6000)).unwrap();
        assert_eq!(ins["plays"], 3, "bob's play is not on alice's curve");
    }

    #[test]
    fn a_scope_of_several_people_holds_to_those_people() {
        let c = conn();
        let two = |ids: &[&str]| -> i64 {
            let scope = Scope { days: 0, span: None, since: None, until: None, before: None, user_ids: ids.iter().map(|s| s.to_string()).collect(), library_id: None, min_play_s: 0, perms: crate::auth::Perms::ALL, access: crate::access::Access::everything(), viewer: None };
            let cond = scope.cond();
            c.query_row(&format!("SELECT COUNT(*) FROM playbacks p {}", cond.sql()), params_from_iter(cond.args.iter()), |r| r.get(0)).unwrap()
        };
        assert_eq!(two(&[]), 3, "nobody named means everybody");
        assert_eq!(two(&["u1"]), 2);
        assert_eq!(two(&["u1", "u2"]), 3);
        assert_eq!(two(&["u2"]), 1);
        assert_eq!(two(&["nobody"]), 0);
    }

    #[test]
    fn the_media_type_filter_can_ask_for_several_kinds_and_for_the_rest() {
        // "Other" is not a type but the absence of the three FinStats names by themselves, so it
        // cannot go in the same IN list, and asking for Movies *and* Other has to mean either.
        assert_eq!(type_clause(&[]), None);
        let (sql, vals) = type_clause(&["Movie".into(), "Episode".into()]).unwrap();
        assert_eq!(sql, "(p.item_type IN (?, ?))");
        assert_eq!(vals, ["Movie", "Episode"]);
        let (sql, vals) = type_clause(&["Other".into()]).unwrap();
        assert_eq!(sql, "(p.item_type NOT IN ('Movie', 'Episode', 'Audio'))");
        assert!(vals.is_empty());
        let (sql, vals) = type_clause(&["Movie".into(), "Other".into()]).unwrap();
        assert_eq!(sql, "(p.item_type IN (?) OR p.item_type NOT IN ('Movie', 'Episode', 'Audio'))");
        assert_eq!(vals, ["Movie"]);
        // Asking for all four is asking for everything, which is no filter at all.
        assert_eq!(type_clause(&["Movie".into(), "Episode".into(), "Audio".into(), "Other".into()]), None);
    }

    #[test]
    fn only_a_tracker_finstats_knows_can_be_filtered_on() {
        // The value reaches SQL, so it is chosen from a list rather than passed through. Anything
        // else means "all of them", which is what the filter shows when it is not set.
        assert_eq!(source_filter(Some("live")), Some("live"));
        assert_eq!(source_filter(Some("jellystat")), Some("jellystat"));
        assert_eq!(source_filter(Some("streamystats")), Some("streamystats"));
        for all in [None, Some(""), Some("all"), Some("LIVE"), Some("' OR 1=1 --"), Some("jellystat' --")] {
            assert_eq!(source_filter(all), None, "{all:?}");
        }
    }

    /// Every tracker a play can come from is one the Activity filter offers: Tautulli's plays came in with 2.1.2 and
    /// could not be filtered on, because the list was written down beside the importers rather than from them.
    #[test]
    fn every_tracker_a_play_comes_from_can_be_filtered_on() {
        for source in [crate::collector::SOURCE, crate::import::SOURCE, crate::streamystats::SOURCE, crate::tautulli::SOURCE] {
            assert_eq!(source_filter(Some(source)), Some(source), "{source}");
        }
        assert_eq!(SOURCES.len(), 4, "a new producer joins the list above as well");
    }

    #[test]
    fn the_trackers_a_history_came_from_are_listed_in_one_order_and_only_where_they_are() {
        let c = conn();
        // Always the same order, whatever order the rows are in, so the filter never reshuffles.
        assert_eq!(sources_present(&c, &Cond::default()).unwrap(), ["live", "jellystat", "streamystats"]);
        // Somebody who may only see their own plays is told only about their own history: bob's
        // Streamystats rows are not alice's business, and a filter for them would say they exist.
        let mut alice = Cond::default();
        alice.add("p.user_id = ?", "u1".to_string());
        assert_eq!(sources_present(&c, &alice).unwrap(), ["live", "jellystat"]);
        let mut bob = Cond::default();
        bob.add("p.user_id = ?", "u2".to_string());
        assert_eq!(sources_present(&c, &bob).unwrap(), ["streamystats"]);
        // An install that has never imported anything has nothing to choose between.
        c.execute("DELETE FROM playbacks WHERE source <> 'live'", []).unwrap();
        assert_eq!(sources_present(&c, &Cond::default()).unwrap(), ["live"]);
    }

    #[test]
    fn asking_which_trackers_a_history_came_from_never_reads_the_whole_table() {
        // It runs on every page of Activity, so it must be a seek per tracker rather than a scan:
        // on a long history three scans would cost more than the page itself.
        let c = conn();
        let plan: Vec<String> = c
            .prepare("EXPLAIN QUERY PLAN SELECT EXISTS(SELECT 1 FROM playbacks p WHERE p.source = 'jellystat')")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(plan.iter().any(|p| p.contains("idx_pb_source")), "{plan:?}");
        assert!(!plan.iter().any(|p| p.contains("SCAN playbacks")), "{plan:?}");
    }

    #[test]
    fn a_search_word_can_never_grow_into_a_pattern_sqlite_refuses() {
        // SQLite's own limit is 50 000 characters; over it, LIKE is an error and the request a 500.
        let long = "x".repeat(200_000);
        let words = like_words(Some(&long));
        assert_eq!(words.len(), 1);
        assert_eq!(words[0].len(), 102, "%…% around 100 characters");
        // Only the first eight words are used, and each is escaped so that % and _ are not wildcards.
        let many = (0..20).map(|i| format!("w{i}")).collect::<Vec<_>>().join(" ");
        assert_eq!(like_words(Some(&many)).len(), 8);
        assert_eq!(like_words(Some("100%_a\\b")), vec![r"%100\%\_a\\b%"]);
        assert!(like_words(None).is_empty() && like_words(Some("   ")).is_empty());
        // Escaping happens after the cut, so a trim can never leave half of an escape pair behind.
        let backslashes = "\\".repeat(200);
        let one = &like_words(Some(&backslashes))[0];
        assert_eq!(one.matches("\\\\").count(), 100, "{one}");
    }

    #[test]
    fn order_by_only_accepts_known_columns() {
        let default = "p.ended_at DESC, p.id DESC";
        assert_eq!(order_by(&ACTIVITY_SORTS, Some("watched"), Some("asc"), default), "(p.duration_s) IS NULL, p.duration_s ASC, p.ended_at DESC, p.id DESC");
        assert!(order_by(&ACTIVITY_SORTS, Some("watched"), Some("sideways"), default).contains("p.duration_s DESC"));
        assert_eq!(DIRS.map(|dir| order_by(&[("a", "a")], Some("a"), Some(dir), "id")), ["(a) IS NULL, a ASC, id", "(a) IS NULL, a DESC, id"], "the words offered are the words read");
        // Anything that is not on the list never reaches the SQL.
        assert_eq!(order_by(&ACTIVITY_SORTS, Some("p.id; DROP TABLE playbacks"), Some("asc"), default), default);
        assert_eq!(order_by(&ACTIVITY_SORTS, None, None, default), default);
    }

    // ---- Simple mode's Graphs: a breakdown of plays by one thing, split by another

    fn graphs_conn() -> Connection {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alice', 0, 0), ('u2', 'bob', 0, 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, client, play_method, width, height, transcode, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie',   'Jellyfin Web',     'DirectPlay', 1920, 1080, NULL, 100, 700, 600),
               ('live', 'u1', 'alice', 'e1', 'Pilot',          'Episode', 'Jellyfin Web',     'Transcode',  3840, 2160, '{\"is_video_direct\": false, \"width\": 1280, \"height\": 720}', 800, 1100, 300),
               ('live', 'u2', 'bob',   'e2', 'Second',         'Episode', 'Jellyfin Android', 'DirectStream', 1920, 1080, '{\"is_video_direct\": true}', 1200, 1500, 300),
               ('live', 'u2', 'bob',   'a1', 'A song',         'Audio',   'Jellyfin Web',     'DirectPlay', NULL, NULL, NULL, 1600, 1800, 200);",
        )
        .unwrap();
        c
    }

    fn split_of(c: &Connection, group: Group, by: SplitBy, rank: Rank, limit: usize) -> Value {
        breakdown(c, &everyone().resolve(c).unwrap(), group, by, rank, limit).unwrap()
    }

    /// A title's page and a person's page each list who watched, and each typed the query out. It is one now, asked of
    /// the plays either page is about: the same columns, the longest watch first.
    #[test]
    fn a_title_and_a_person_list_their_watchers_alike() {
        let c = graphs_conn();
        c.execute_batch(
            "UPDATE users SET image_tag = 'tag' WHERE id = 'u2';
             INSERT INTO item_people(item_id, person_id, name, kind, role, sort, has_image) VALUES ('i1', 'p1', 'Ada Reyes', 'Actor', 'Bunny', 0, 0), ('e1', 'p1', 'Ada Reyes', 'Director', NULL, 0, 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, client, play_method, started_at, ended_at, duration_s) VALUES
               ('live', 'u2', 'bob', 'i1', 'Big Buck Bunny', 'Movie', 'Jellyfin Web', 'DirectPlay', 2000, 2901, 901),
               ('import', 'gone', 'carol', 'i1', 'Big Buck Bunny', 'Movie', 'Jellyfin Web', 'DirectPlay', 3000, 3100, 100);",
        )
        .unwrap();
        let brief = |cond: &Cond| -> Vec<Value> {
            watchers(&c, cond).unwrap().into_iter().map(|w| json!([w["user_id"], w["user_name"], w["has_image"], w["plays"], w["watch_s"], w["last_played_at"]])).collect()
        };
        let title = everyone().cond().with("p.item_id = ?", "i1".to_string());
        assert_eq!(brief(&title), [json!(["u2", "bob", true, 1, 901, 2901]), json!(["u1", "alice", false, 1, 600, 700]), json!(["gone", "carol", false, 1, 100, 3100])]);
        let person = everyone().cond().with("COALESCE(p.series_id, p.item_id) IN (SELECT item_id FROM item_people WHERE person_id = ?)", "p1".to_string());
        assert_eq!(brief(&person), [json!(["u2", "bob", true, 1, 901, 2901]), json!(["u1", "alice", false, 2, 900, 1100]), json!(["gone", "carol", false, 1, 100, 3100])]);
        let keys: Vec<String> = watchers(&c, &title).unwrap()[0].keys().cloned().collect();
        assert_eq!(keys, ["has_image", "last_played_at", "plays", "user_id", "user_name", "watch_s"]);
        // And what a person's page counts beside its totals.
        assert_eq!(Value::Object(kinds(&c, &everyone().cond().with("p.user_id = ?", "u1".to_string())).unwrap()), json!({ "movies": 1, "episodes": 1, "tracks": 0 }));
        assert_eq!(Value::Object(kinds(&c, &everyone().cond().with("p.user_id = ?", "nobody".to_string())).unwrap()), json!({ "movies": 0, "episodes": 0, "tracks": 0 }));
    }

    /// Three kinds are charted by name and the rest as one: in the split's parts, the heatmap's, the Activity filter, and
    /// the SQL that says which a play is. They are one list, so a kind added to it reaches all four.
    #[test]
    fn the_kinds_charted_are_one_list() {
        let c = graphs_conn();
        c.execute_batch("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, client, play_method, started_at, ended_at, duration_s) VALUES ('live', 'u1', 'alice', 'v1', 'A clip', 'MusicVideo', 'Jellyfin Web', 'DirectPlay', 2000, 2100, 100)").unwrap();
        assert_eq!(SplitBy::Type.sql(), "CASE WHEN p.item_type IN ('Movie', 'Episode', 'Audio') THEN p.item_type ELSE 'Other' END");
        assert_eq!(SplitBy::Type.keys(), TYPE_GROUPS);
        assert_eq!(TYPE_GROUPS[..CHARTED_TYPES.len()], CHARTED_TYPES);
        let heat = heatmap(&c, &everyone().cond()).unwrap();
        let by_type = heat["by_type"].as_object().unwrap();
        assert_eq!(by_type.keys().map(String::as_str).collect::<std::collections::BTreeSet<_>>(), TYPE_GROUPS.into_iter().collect());
        let plays = |kind: &str| by_type[kind]["hour"].as_array().unwrap().iter().map(|h| h[0].as_i64().unwrap()).sum::<i64>();
        assert_eq!(TYPE_GROUPS.map(plays), [1, 2, 1, 1], "a film, two episodes, a song, and the clip as the rest");
        let split = split_of(&c, Group::Client, SplitBy::Type, Rank::Plays, 1);
        assert_eq!(split["rows"][0]["by"], json!({ "Movie": [1, 600], "Episode": [1, 300], "Audio": [1, 200], "Other": [1, 100] }));
        assert_eq!(type_clause(&["Other".to_string()]), Some(("(p.item_type NOT IN ('Movie', 'Episode', 'Audio'))".to_string(), vec![])));
    }

    /// Top platforms, each split by the kind of media played on it: ranked by plays, each kind as [plays, seconds].
    #[test]
    fn a_breakdown_ranks_its_rows_and_splits_each_by_kind_of_media() {
        let c = graphs_conn();
        let v = split_of(&c, Group::Client, SplitBy::Type, Rank::Plays, 10);
        assert_eq!(v["keys"], json!(["Movie", "Episode", "Audio", "Other"]));
        let rows = v["rows"].as_array().unwrap();
        assert_eq!(rows.iter().map(|r| r["name"].clone()).collect::<Vec<_>>(), vec![json!("Jellyfin Web"), json!("Jellyfin Android")]);
        assert_eq!((rows[0]["plays"].clone(), rows[0]["watch_s"].clone()), (json!(3), json!(1100)));
        assert_eq!(rows[0]["by"], json!({ "Movie": [1, 600], "Episode": [1, 300], "Audio": [1, 200], "Other": [0, 0] }));
        let one = split_of(&c, Group::Client, SplitBy::Type, Rank::Plays, 1);
        assert_eq!(one["rows"].as_array().unwrap().len(), 1, "no more than asked for");
    }

    /// People, split by how they played: the name is the person's as Jellyfin has it, and the id travels with it.
    #[test]
    fn a_breakdown_by_person_splits_by_stream_type_and_ranks_by_what_was_asked() {
        let c = graphs_conn();
        let v = split_of(&c, Group::User, SplitBy::Method, Rank::Watch, 10);
        assert_eq!(v["keys"], json!(["DirectPlay", "DirectStream", "Transcode"]));
        let rows = v["rows"].as_array().unwrap();
        assert_eq!((rows[0]["id"].clone(), rows[0]["name"].clone()), (json!("u1"), json!("alice")), "alice watched longer");
        assert_eq!(rows[0]["by"], json!({ "DirectPlay": [1, 600], "DirectStream": [0, 0], "Transcode": [1, 300] }));
        assert_eq!(rows[1]["by"]["DirectStream"], json!([1, 300]));
    }

    /// Rows that tie are in the order of their names, whatever case they are written in.
    #[test]
    fn rows_of_a_split_that_tie_are_in_the_order_of_their_names_whatever_their_case() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, play_method, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'carol', 'i1', 'Big Buck Bunny', 'Movie', 'DirectPlay', 100, 160, 60), ('live', 'u2', 'Bob', 'i1', 'Big Buck Bunny', 'Movie', 'DirectPlay', 200, 260, 60),
               ('live', 'u3', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 'DirectPlay', 300, 360, 60), ('live', 'u4', 'Dana', 'i1', 'Big Buck Bunny', 'Movie', 'DirectPlay', 400, 520, 120),
               ('live', 'u5', 'erin', 'i1', 'Big Buck Bunny', 'Movie', 'DirectPlay', 500, 530, 30), ('live', 'u5', 'erin', 'i1', 'Big Buck Bunny', 'Movie', 'DirectPlay', 600, 630, 30)",
        )
        .unwrap();
        let names = |rank| split_of(&c, Group::User, SplitBy::Type, rank, 10)["rows"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(Rank::Plays), ["erin", "Dana", "alice", "Bob", "carol"], "most plays, then the longest watch, then by name");
        assert_eq!(names(Rank::Watch), ["Dana", "erin", "alice", "Bob", "carol"], "the longest watch, then most plays, then by name");
    }

    /// The source is the file's resolution; the stream is what was sent, which a video transcode changes. Music has none.
    #[test]
    fn stream_resolution_is_what_a_transcode_sent_and_source_resolution_is_the_file() {
        let c = graphs_conn();
        let names = |g| split_of(&c, g, SplitBy::Method, Rank::Plays, 10)["rows"].as_array().unwrap().iter().map(|r| (r["name"].as_str().unwrap().to_string(), r["plays"].as_i64().unwrap())).collect::<Vec<_>>();
        assert_eq!(names(Group::SourceResolution), vec![("1080p".to_string(), 2), ("4K".to_string(), 1)]);
        assert_eq!(names(Group::StreamResolution), vec![("1080p".to_string(), 2), ("720p".to_string(), 1)]);
    }

    /// A resolution is worked out once for each size there is, not for every play: the class reads the width and the height
    /// fourteen times, and pasted in where each is read (and again for its name) a play's transcode was parsed 84 times,
    /// twice as slow on a million plays as the split by the file's resolution.
    #[test]
    fn a_split_by_resolution_reads_each_plays_size_once() {
        let sql = split_sql(Group::StreamResolution, SplitBy::Method, "");
        assert_eq!(sql.matches("json_extract").count(), 6, "{sql}");
        assert_eq!(split_sql(Group::SourceResolution, SplitBy::Method, "").matches("p.width").count(), 1);
    }

    /// Rows are gathered by key with a look-up, not by searching everything gathered so far: by person, a server of tens
    /// of thousands of accounts made that quadratic, seconds of a pooled connection held for one chart. Held by how often
    /// two keys are compared, which a clock only hinted at: 40,000 people in two parts each are 80,000 rows and a
    /// comparison or so a row, where the search made 800 million.
    #[test]
    fn rows_are_gathered_by_key_with_a_look_up_and_not_a_search() {
        thread_local! {
            static COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        }
        #[derive(Clone)]
        struct Person(u32);
        impl PartialEq for Person {
            fn eq(&self, other: &Person) -> bool {
                COMPARED.with(|c| c.set(c.get() + 1));
                self.0 == other.0
            }
        }
        impl Eq for Person {}
        impl std::hash::Hash for Person {
            fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
                self.0.hash(state);
            }
        }
        let (people, rows) = (40_000u32, 80_000usize);
        let mut gathered: Gathered<Person, u32> = Gathered::default();
        for _part in 0..2 {
            for who in (0..people).rev() {
                *gathered.row(&Person(who), || 0) += 1;
            }
        }
        assert_eq!(gathered.rows.len(), people as usize);
        assert!(gathered.rows.iter().zip((0..people).rev()).all(|((who, parts), met)| who.0 == met && *parts == 2), "one row a person, in the order first met");
        let compared = COMPARED.with(std::cell::Cell::get);
        assert!(compared <= 4 * rows, "{compared} comparisons of two keys for {rows} rows");
    }

    /// The same through the query, at the size that hurt: every person is one row, and ten are answered.
    #[test]
    fn a_split_of_many_people_is_gathered_in_one_pass() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < 40000)
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, play_method, started_at, ended_at, duration_s)
             SELECT 'live', 'u' || i, 'person ' || i, 'i1', 'Big Buck Bunny', CASE WHEN i % 2 THEN 'Movie' ELSE 'Episode' END, 'DirectPlay', i, i + 60, 60 FROM k",
        )
        .unwrap();
        let v = split_of(&c, Group::User, SplitBy::Type, Rank::Plays, 10);
        let rows = v["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 10);
        assert!(rows.iter().all(|r| r["plays"] == 1 && r["watch_s"] == 60), "a person's one play is one row: {rows:?}");
        assert_eq!(split_of(&c, Group::User, SplitBy::Type, Rank::Plays, 50_000)["rows"].as_array().unwrap().len(), 40_000, "nobody twice, nobody missing");
    }

    /// Day by day the series has no gaps; month by month it runs from the first month to this one.
    #[test]
    fn a_breakdown_over_time_is_gap_free_by_day_and_by_month() {
        let c = crate::db::test_conn();
        let noon = today_at_noon(&c);
        c.execute(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, play_method, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 'Transcode', ?1, ?1 + 60, 60),
               ('live', 'u1', 'alice', 'i2', 'Sintel', 'Movie', 'DirectPlay', ?2, ?2 + 60, 60)",
            [noon - 2 * 86_400, noon],
        )
        .unwrap();
        let days = split_of(&c, Group::Day, SplitBy::Method, Rank::Plays, 10);
        assert_eq!(days["bucket"], json!("day"));
        let rows = days["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3, "the empty day between is there");
        assert_eq!((rows[0]["by"]["Transcode"].clone(), rows[1]["plays"].clone(), rows[2]["by"]["DirectPlay"].clone()), (json!([1, 60]), json!(0), json!([1, 60])));

        c.execute("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES ('live', 'u1', 'alice', 'i3', 'Old', 'Episode', ?1, ?1 + 60, 60)", [noon - 75 * 86_400]).unwrap();
        let months = split_of(&c, Group::Month, SplitBy::Type, Rank::Plays, 10);
        assert_eq!(months["bucket"], json!("month"));
        let rows = months["rows"].as_array().unwrap();
        let this: String = c.query_row("SELECT strftime('%Y-%m', 'now', 'localtime')", [], |r| r.get(0)).unwrap();
        let first: String = c.query_row("SELECT strftime('%Y-%m', ?1, 'unixepoch', 'localtime')", [noon - 75 * 86_400], |r| r.get(0)).unwrap();
        assert_eq!((rows[0]["date"].as_str().unwrap(), rows.last().unwrap()["date"].as_str().unwrap()), (first.as_str(), this.as_str()));
        assert!((3..=4).contains(&rows.len()), "every month between, even one without a play");
        assert_eq!(rows.iter().map(|r| r["plays"].as_i64().unwrap()).sum::<i64>(), 3);
        assert_eq!(rows[0]["by"]["Episode"], json!([1, 60]));
    }

    #[test]
    fn a_breakdown_is_asked_for_by_name() {
        assert_eq!(Group::asked("client"), Some(Group::Client));
        assert_eq!(Group::asked("stream_resolution"), Some(Group::StreamResolution));
        assert_eq!(Group::asked("month"), Some(Group::Month));
        assert_eq!(Group::asked("p.client; DROP TABLE playbacks"), None);
        assert_eq!(SplitBy::asked(Some("method")), SplitBy::Method);
        assert_eq!(SplitBy::asked(None), SplitBy::Type);
        assert_eq!(SPLIT_BY.map(|b| SplitBy::asked(Some(b))), [SplitBy::Type, SplitBy::Method], "the words offered are the words read");
    }

    /// Each bucket of the peak says the most of each way of playing at once that day, as Tautulli-style graphs draw it.
    #[test]
    fn the_peak_of_each_day_is_split_by_stream_type() {
        let c = crate::db::test_conn();
        let noon = today_at_noon(&c);
        c.execute(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, play_method, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 'Transcode',  ?1, ?1 + 600, 600),
               ('live', 'u2', 'bob',   'i2', 'Sintel',         'Movie', 'Transcode',  ?1 + 10, ?1 + 600, 590),
               ('live', 'u3', 'carol', 'i3', 'Tears of Steel', 'Movie', 'DirectPlay', ?1 + 20, ?1 + 600, 580)",
            [noon],
        )
        .unwrap();
        let scope = Scope { days: 1, ..everyone() }.resolve(&c).unwrap();
        let v = concurrency(&c, &scope, &scope.cond()).unwrap();
        let today = v["series"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(today["peak"], json!(3));
        assert_eq!(today["by"], json!({ "Transcode": 2, "DirectStream": 0, "DirectPlay": 1 }));
    }

    /// A ranked list says whether each person or title has a picture (and a title a backdrop), so a page asks for none that
    /// is not there: a person without one was a 404 in every card that listed them.
    #[test]
    fn a_top_list_says_which_rows_have_a_picture() {
        let c = graphs_conn();
        c.execute_batch(
            "UPDATE users SET image_tag = 'abc' WHERE id = 'u1';
             INSERT INTO items(id, name, type, image_tag, backdrop_tag, updated_at) VALUES ('i1', 'Big Buck Bunny', 'Movie', 'p1', NULL, 0);",
        )
        .unwrap();
        let cond = everyone().resolve(&c).unwrap().cond();
        let people: Vec<(Value, Value)> = top(&c, &cond, "users", 10, Rank::Plays).unwrap().iter().map(|r| (r["id"].clone(), r["has_image"].clone())).collect();
        assert!(people.contains(&(json!("u1"), json!(true))) && people.contains(&(json!("u2"), json!(false))), "{people:?}");
        let film = &top(&c, &cond, "movies", 10, Rank::Plays).unwrap()[0];
        assert_eq!((film["has_image"].clone(), film["has_backdrop"].clone()), (json!(true), json!(false)));
    }

    /// A profile's four figures (today, the last 7 and 30 days, all time) come from one pass over one person's or one
    /// library's plays, counted as every other page counts them: whole local days, and only plays long enough to count.
    #[test]
    fn the_spans_of_a_profile_are_one_pass_counted_like_every_page() {
        let c = crate::db::test_conn();
        let noon = today_at_noon(&c);
        c.execute(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, library_id, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 'l1', ?1, ?1 + 600, 600),
               ('live', 'u1', 'alice', 'i2', 'Sintel', 'Movie', 'l1', ?2, ?2 + 300, 300),
               ('live', 'u1', 'alice', 'i3', 'Tears of Steel', 'Movie', 'l1', ?3, ?3 + 200, 200),
               ('live', 'u1', 'alice', 'i4', 'A trailer', 'Movie', 'l1', ?1, ?1 + 10, 10),
               ('live', 'u2', 'bob', 'i1', 'Big Buck Bunny', 'Movie', 'l2', ?1, ?1 + 600, 600)",
            [noon, noon - 3 * 86_400, noon - 100 * 86_400],
        )
        .unwrap();
        let scope = Scope { user_ids: vec!["u1".into()], min_play_s: 30, ..everyone() };
        let got: Vec<(i64, i64, i64)> = spans(&c, &scope).unwrap().iter().map(|s| (s["days"].as_i64().unwrap(), s["plays"].as_i64().unwrap(), s["watch_s"].as_i64().unwrap())).collect();
        assert_eq!(got, vec![(1, 1, 600), (7, 2, 900), (30, 2, 900), (0, 3, 1100)], "the trailer is too short to count, and bob is not alice");
        for d in [1, 7, 30, 0] {
            let one = Scope { days: d, ..scope.clone() }.resolve(&c).unwrap();
            let t = totals(&c, &one.cond()).unwrap();
            let s = spans(&c, &scope).unwrap().into_iter().find(|s| s["days"] == json!(d)).unwrap();
            assert_eq!((s["plays"].clone(), s["watch_s"].clone()), (t["plays"].clone(), t["watch_s"].clone()), "{d} days counts as the totals do");
        }
        let lib = Scope { library_id: Some("l2".into()), ..everyone() };
        assert_eq!(spans(&c, &lib).unwrap()[3]["plays"], json!(1));

        // The page's subject comes with them, so a profile is one request: the person's row, or the library's.
        c.execute_batch("INSERT INTO users(id, name, is_admin, image_tag, updated_at) VALUES ('u1', 'alice', 0, 'abc', 0);
                         INSERT INTO libraries(id, name, collection_type, updated_at) VALUES ('l2', 'Films', 'movies', 0);").unwrap();
        let person = spans_answer(&c, &scope).unwrap();
        assert_eq!((person["user"]["name"].clone(), person["user"]["has_image"].clone(), person["spans"][3]["plays"].clone()), (json!("alice"), json!(true), json!(3)));
        assert_eq!(person["library"], Value::Null);
        let shelf = spans_answer(&c, &lib).unwrap();
        assert_eq!((shelf["library"]["name"].clone(), shelf["user"].clone()), (json!("Films"), Value::Null));
        assert_eq!(spans_answer(&c, &Scope { user_ids: vec!["nobody".into()], ..everyone() }).unwrap()["user"], Value::Null, "nobody by that id");
    }

    /// What a page links to is a title the library has: a person's and a library's last play, and every title a top list
    /// names, say whether it is still there, as a play does (`item_exists`), so a removed or never-attached title is
    /// named without a link to a page that would say "No such title".
    #[test]
    fn last_plays_and_top_titles_say_whether_the_library_still_has_them() {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alice', 0, 0), ('u2', 'bob', 0, 0);
             INSERT INTO libraries(id, name, collection_type, updated_at) VALUES ('l1', 'Films', 'movies', 0), ('l2', 'Old', 'movies', 0);
             INSERT INTO items(id, name, type, library_id, removed, updated_at) VALUES ('here', 'Big Buck Bunny', 'Movie', 'l1', 0, 0), ('gone', 'Sintel', 'Movie', 'l2', 1, 0);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, library_id, started_at, ended_at, duration_s) VALUES
               ('live', 'u1', 'alice', 'here', 'Big Buck Bunny', 'Movie', 'l1', 100, 700, 600),
               ('live', 'u2', 'bob', 'gone', 'Sintel', 'Movie', 'l2', 100, 700, 600),
               ('import', 'u2', 'bob', 'plex:42', 'Elephants Dream', 'Movie', 'l2', 800, 1400, 600);",
        )
        .unwrap();
        let scope = everyone().resolve(&c).unwrap();
        let last = |rows: Vec<Value>, id: &str| rows.into_iter().find(|r| r["id"] == json!(id)).map(|r| r["last_item_exists"].clone()).unwrap();
        assert_eq!(last(user_rows(&c, &scope, None).unwrap(), "u1"), json!(true));
        assert_eq!(last(user_rows(&c, &scope, None).unwrap(), "u2"), json!(false), "bob last played a title never attached");
        assert_eq!(last(library_rows(&c, &scope, None).unwrap(), "l1"), json!(true));
        assert_eq!(last(library_rows(&c, &scope, None).unwrap(), "l2"), json!(false));
        let films: Vec<(Value, Value)> = top(&c, &scope.cond(), "movies", 10, Rank::Plays).unwrap().into_iter().map(|r| (r["id"].clone(), r["item_exists"].clone())).collect();
        assert!(films.contains(&(json!("here"), json!(true))) && films.contains(&(json!("gone"), json!(false))) && films.contains(&(json!("plex:42"), json!(false))), "{films:?}");
    }

    /// FinStats follows Jellyfin: bob may open the library "films" and not "adult". Nothing of "adult" reaches him: not the
    /// library, its titles, a title's page, its cast, nor a search. His own play of a title there is still his history.
    #[tokio::test]
    async fn a_person_kept_out_of_a_library_finds_nothing_of_it() {
        let app = crate::state::test_app();
        app.db
            .call(|c| {
                c.execute_batch(
                    "INSERT INTO libraries(id, name, updated_at) VALUES ('1:films', 'Films', 0), ('1:adult', 'Late films', 0);
                     INSERT INTO items(id, library_id, type, name, removed, updated_at, size_bytes) VALUES
                       ('1:bbb', '1:films', 'Movie', 'Big Buck Bunny', 0, 0, 100), ('1:late', '1:adult', 'Movie', 'Elephants Dream', 0, 0, 900);
                     INSERT INTO item_people(item_id, person_id, kind, name, sort) VALUES ('1:late', '1:p1', 'Actor', 'Proog', 0), ('1:bbb', '1:p2', 'Actor', 'Bunny', 0);
                     INSERT INTO users(id, name, is_admin, updated_at, access_all, access_libraries) VALUES ('bob', 'bob', 0, 0, 0, '[\"1:films\"]');
                     INSERT INTO playbacks(user_id, user_name, item_id, item_name, item_type, library_id, started_at, ended_at, duration_s, source)
                       VALUES ('bob', 'bob', '1:late', 'Elephants Dream', 'Movie', '1:adult', 1000, 2000, 1000, 'live');",
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let bob = AuthUser {
            id: "bob".into(), name: "bob".into(), is_admin: false, credential: crate::auth::Credential::Session, ip: None,
            perms: crate::auth::Perms { see_everyone: true, ..Default::default() },
        };
        let status = |r: ApiResult| r.err().map(|e| e.0);
        let libs = libraries(State(app.clone()), bob.clone(), Query(FilterQuery::default())).await.unwrap().0;
        let ids: Vec<&str> = libs["libraries"].as_array().unwrap().iter().filter_map(|l| l["id"].as_str()).collect();
        assert_eq!(ids, ["1:films"]);
        assert_eq!(status(library_detail(State(app.clone()), bob.clone(), Path("adult".into()), Query(FilterQuery::default())).await), Some(axum::http::StatusCode::NOT_FOUND));
        assert!(library_detail(State(app.clone()), bob.clone(), Path("films".into()), Query(FilterQuery::default())).await.is_ok());
        assert_eq!(status(item_detail(State(app.clone()), bob.clone(), Path("late".into()), Query(FilterQuery::default())).await), Some(axum::http::StatusCode::NOT_FOUND), "the same 404 as a title that does not exist");
        assert!(item_detail(State(app.clone()), bob.clone(), Path("bbb".into()), Query(FilterQuery::default())).await.is_ok());
        assert_eq!(status(person_detail(State(app.clone()), bob.clone(), Path("p1".into()), Query(FilterQuery::default())).await), Some(axum::http::StatusCode::NOT_FOUND), "somebody only in what he may not see");
        let found = |q: &str| {
            let (app, bob) = (app.clone(), bob.clone());
            let q = q.to_string();
            async move { search(State(app), bob, Query(SearchQuery { q: Some(q), limit: None })).await.unwrap().0 }
        };
        let late = found("elephants").await;
        assert_eq!((late["items"].as_array().unwrap().len(), late["people"].as_array().unwrap().len()), (0, 0), "{late}");
        assert_eq!(found("proog").await["people"].as_array().unwrap().len(), 0, "nor anybody all of whose titles he may not see");
        assert_eq!(found("bunny").await["items"].as_array().unwrap().len(), 1);
        let made_up = library_insights(State(app.clone()), bob.clone(), Query(LibraryInsightsQuery { library_id: None })).await.unwrap().0;
        assert_eq!(made_up["totals"]["size_bytes"], 100, "the make-up of what he may see");
        let mine = activity(State(app.clone()), bob.clone(), Query(ActivityQuery::default())).await.unwrap().0;
        assert_eq!(mine["total"], 1, "his own play is still his history: {mine}");
    }
}
