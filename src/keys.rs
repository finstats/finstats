//! API keys: a second way to prove who a request is, for scripts, dashboards and calendars. Anyone signed in may make one
//! for themselves, and says what it may do (`grants.rs`), whose data it reads, from which addresses and for how long; it
//! never does more than they may themselves, read fresh on every request (`auth::resolve_key_in`), and dies with their
//! access. Administrators see and may revoke everyone's. A key is shown once, when it is made or rolled, and stored only as
//! a hash; managing keys takes a signed-in browser, so a leaked key cannot mint its own successors.

use anyhow::Result;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::addresses::{self, Bad, Range};
use crate::audit::{self, Actor};
use crate::auth::{self, AuthUser, Credential};
use crate::db::rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use crate::db;
use crate::grants::{self, Grants, KeyGrant};
use crate::i18n::t;
use crate::state::{ApiError, ApiResult, App, FormError, FormResult, Settings};
use crate::stats::rows_json;

/// Live keys one person may hold at once, and the run-out ones kept beside them to be given more time.
pub const MAX_KEYS_PER_USER: i64 = 20;
/// The longest a key is given, or waits to begin.
const FURTHEST_S: i64 = 3650 * 86_400;
/// Addresses and ranges one list may hold.
const MAX_RANGES: usize = 20;

/// A key has run out once the moment it was given until is reached; one given no end never does. The rule is said
/// here once, as SQL over `api_keys` (the moment is `?2`) and for a key already read, so that what counts as live, what
/// is cleared away, what is given more time and what a key still opens (`auth::resolve_key_in`) cannot come to differ.
pub(crate) const RUN_OUT: &str = "(expires_at IS NOT NULL AND expires_at <= ?2)";

/// [`RUN_OUT`], for a key already read.
pub(crate) fn run_out(expires_at: Option<i64>, now: i64) -> bool {
    expires_at.is_some_and(|end| end <= now)
}

/// Keys that still open something: not revoked, not run out, those yet to begin included.
pub fn live_keys(c: &Connection, user_id: &str, now: i64) -> Result<i64> {
    Ok(c.query_row(&format!("SELECT COUNT(*) FROM api_keys WHERE user_id = ?1 AND revoked_at IS NULL AND NOT {RUN_OUT}"), params![user_id, now], |r| r.get(0))?)
}

pub fn may_mint(live: i64) -> bool {
    live < MAX_KEYS_PER_USER
}

fn too_many() -> ApiError {
    ApiError::bad_request(t("server.keys.too_many", &[("max", MAX_KEYS_PER_USER.into())]))
}

// ---------------------------------------------------------------- what is asked for

/// A key as a form describes it, whole: the same for a new one and for a change.
#[derive(Deserialize, Default, Clone)]
pub struct KeyBody {
    #[serde(default)]
    name: String,
    #[serde(default)]
    permissions: Vec<String>,
    /// Asked for rather than guessed: a key for everybody's data is never one by default.
    people: Option<String>,
    #[serde(default)]
    ip_allow: Vec<String>,
    #[serde(default)]
    ip_deny: Vec<String>,
    starts_at: Option<i64>,
    expires_at: Option<i64>,
}

/// The same, checked: what the database is given.
#[derive(Debug, PartialEq)]
pub struct Asked {
    name: String,
    grant: KeyGrant,
    ip_allow: Vec<String>,
    ip_deny: Vec<String>,
    starts_at: Option<i64>,
    expires_at: Option<i64>,
}

fn ranges(field: &'static str, list: &[String]) -> Result<Vec<String>, FormError> {
    let list: Vec<&str> = list.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    if list.len() > MAX_RANGES {
        return Err(FormError::at(field, t("server.keys.ranges", &[("max", (MAX_RANGES as i64).into())])));
    }
    let read = list.into_iter().map(|s| {
        Range::parse(s).map_err(|bad| {
            let key = match bad {
                Bad::Address => "server.keys.bad_address",
                Bad::Prefix => "server.keys.bad_prefix",
            };
            FormError::at(field, t(key, &[("address", s.chars().take(60).collect::<String>().into())]))
        })
    });
    Ok(addresses::names(&read.collect::<Result<Vec<_>, _>>()?))
}

/// A name as a form gives it: something, of at most 60 characters. `refusal` is the catalogue's sentence for anything else.
fn named<'a>(name: &'a str, refusal: &str) -> Result<&'a str, FormError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(FormError::at("name", t(refusal, &[])));
    }
    Ok(name)
}

/// The permissions a form names: at least one, and every one of them known.
fn named_permissions(names: &[String]) -> Result<Grants, FormError> {
    let bad = |message: String| FormError::at("permissions", message);
    let can = Grants::parse(names.iter().map(String::as_str))
        .map_err(|unknown| bad(t("server.keys.unknown_permission", &[("name", unknown.chars().take(60).collect::<String>().into())])))?;
    if can.is_empty() {
        return Err(bad(t("server.keys.no_permission", &[])));
    }
    Ok(can)
}

/// Whose data a form asks for: everybody's (true) or its maker's own. Said, never guessed.
fn named_people(people: Option<&str>) -> Result<bool, FormError> {
    match people {
        Some("everyone") => Ok(true),
        Some("me") => Ok(false),
        _ => Err(FormError::at("people", t("server.keys.people", &[]))),
    }
}

/// What a form asks for, if this person may ask for it.
pub fn check(body: &KeyBody, user: &AuthUser, now: i64) -> Result<Asked, FormError> {
    let name = named(&body.name, "server.keys.name")?;
    let bad = |message: String| FormError::at("permissions", message);
    let can = named_permissions(&body.permissions)?;
    let everyone = named_people(body.people.as_deref())?;
    if everyone && !user.perms.see_everyone {
        return Err(FormError::at("people", t("server.keys.not_everyone", &[])));
    }
    for (group, level) in can.rows() {
        let need = group.need(level).expect("a permission there is");
        let said = || grants::said(group, level).into();
        if !grants::holds(&need, user.is_admin, user.perms) {
            return Err(bad(t("server.keys.not_yours", &[("permission", said())])));
        }
        if need.everyone && !everyone {
            return Err(bad(t("server.keys.needs_everyone", &[("permission", said())])));
        }
    }
    let (ip_allow, ip_deny) = (ranges("ip_allow", &body.ip_allow)?, ranges("ip_deny", &body.ip_deny)?);
    if body.starts_at.is_some_and(|s| s > now + FURTHEST_S) {
        return Err(FormError::at("starts_at", t("server.keys.too_far", &[])));
    }
    if let Some(end) = body.expires_at {
        let wrong = if end <= now {
            Some("server.keys.ended")
        } else if body.starts_at.is_some_and(|s| end <= s) {
            Some("server.keys.ends_first")
        } else if end > now + FURTHEST_S {
            Some("server.keys.too_far")
        } else {
            None
        };
        if let Some(key) = wrong {
            return Err(FormError::at("expires_at", t(key, &[])));
        }
    }
    Ok(Asked { name: name.to_string(), grant: KeyGrant { can, everyone }, ip_allow, ip_deny, starts_at: body.starts_at, expires_at: body.expires_at })
}

// ---------------------------------------------------------------- what is there

const LIST_SQL: &str = "SELECT k.id, k.name, k.permissions, k.everyone, k.ip_allow, k.ip_deny, k.created_at, k.updated_at, k.rolled_at, k.starts_at, k.expires_at,
                               k.last_used_at, k.last_used_ip, k.user_id, COALESCE(u.name, '?') AS user_name, COALESCE(u.image_tag IS NOT NULL, 0) AS has_image,
                               COALESCE(u.is_admin, 0) AS maker_admin, COALESCE(u.is_disabled OR u.removed, 1) AS shut_out
                        FROM api_keys k LEFT JOIN users u ON u.id = k.user_id WHERE k.revoked_at IS NULL";

/// Keys as the API tells of them, never the secret: `only` one person's, and one of those when `id` says which.
fn keys_in(c: &Connection, settings: &Settings, viewer: &str, only: Option<&str>, id: Option<i64>) -> Result<Vec<Value>> {
    let rows = rows_json(
        c,
        &format!("{LIST_SQL} AND (?1 IS NULL OR k.user_id = ?1) AND (?2 IS NULL OR k.id = ?2) ORDER BY k.created_at DESC, k.id DESC"),
        &[only.map(str::to_string).into(), id.into()],
    )?;
    let mut makers: std::collections::HashMap<String, Option<(bool, auth::Perms)>> = Default::default();
    rows.into_iter()
        .map(|mut r| {
            let text = |r: &serde_json::Map<String, Value>, k: &str| r.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let mut flag = |k: &str| r.remove(k).is_some_and(|v| v.as_bool().unwrap_or_else(|| v.as_i64() == Some(1)));
            let (everyone, admin, shut_out) = (flag("everyone"), flag("maker_admin"), flag("shut_out"));
            let owner = text(&r, "user_id");
            let maker = match makers.get(&owner) {
                Some(m) => *m,
                None => {
                    let m = auth::perms_now(c, &owner, admin, settings)?.filter(|_| !shut_out).map(|p| (admin, p));
                    makers.insert(owner.clone(), m);
                    m
                }
            };
            let grant = KeyGrant { can: Grants::stored(&text(&r, "permissions")), everyone };
            // A maker who may not use FinStats at all holds nothing, not even what everybody has.
            let lost = maker.map_or_else(|| grant.can.names().into_iter().chain(everyone.then(|| grants::people(true).into())).collect(), |(admin, perms)| grant.lost(admin, perms));
            r.insert("permissions".into(), json!(grant.can.names()));
            r.insert("people".into(), json!(grants::people(everyone)));
            for list in ["ip_allow", "ip_deny"] {
                let kept: Value = serde_json::from_str(&text(&r, list)).unwrap_or_else(|_| json!([]));
                r.insert(list.into(), kept);
            }
            r.insert("mine".into(), json!(owner == viewer));
            r.insert("lost".into(), json!(lost));
            Ok(Value::Object(r))
        })
        .collect()
}

fn one_in(c: &Connection, settings: &Settings, viewer: &str, id: i64) -> Result<Value> {
    keys_in(c, settings, viewer, None, Some(id))?.pop().ok_or_else(|| anyhow::anyhow!("the key just written is not there"))
}

/// `GET /api/keys`: one's own keys; every key, with its owner, for a Jellyfin administrator (through a key, only one for
/// everybody). Never the secret.
pub async fn list(State(app): State<App>, user: AuthUser) -> ApiResult {
    let settings = app.settings();
    let only = (!user.admin_of_everyone()).then(|| user.id.clone());
    let keys = app.db.call(move |c| keys_in(c, &settings, &user.id, only.as_deref(), None)).await?;
    Ok(Json(json!({ "keys": keys, "max": MAX_KEYS_PER_USER })))
}

/// `GET /api/keys/permissions`: every permission there is, in words, which of them the caller may give a key, the
/// templates FinStats comes with, and the caller's own (`saved`).
pub async fn permissions(State(app): State<App>, user: AuthUser) -> ApiResult {
    let mut catalogue = grants::catalogue(user.is_admin, user.perms);
    let uid = user.id.clone();
    catalogue["saved"] = app.db.call(move |c| templates_in(c, &uid)).await?.into();
    catalogue["saved_max"] = MAX_TEMPLATES_PER_USER.into();
    Ok(Json(catalogue))
}

/// `GET /api/keys/verify`: what the key sent with the request is, and what of it works now.
pub async fn verify(State(app): State<App>, user: AuthUser) -> ApiResult {
    let Credential::Key { id, grant } = user.credential else { return Err(ApiError::bad_request(t("server.keys.send_one", &[]))) };
    let (name, starts_at, expires_at): (String, Option<i64>, Option<i64>) =
        app.db.call(move |c| Ok(c.query_row("SELECT name, starts_at, expires_at FROM api_keys WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?)).await?;
    Ok(Json(json!({ "id": id, "name": name, "permissions": grant.can.names(), "people": grants::people(grant.everyone),
                    "starts_at": starts_at, "expires_at": expires_at, "user": { "id": user.id, "name": user.name } })))
}

// ---------------------------------------------------------------- made, changed, rolled, revoked

/// Write a new key down for `uid`: its id and its secret, or `None` when they hold as many as one person may.
fn create_key_in(c: &mut Connection, uid: &str, asked: &Asked, now: i64) -> Result<Option<(i64, String)>> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !may_mint(live_keys(&tx, uid, now)?) {
        return Ok(None);
    }
    // Keys that ran out are kept to be given more time, the latest of them: an expiry may be a second away, and keys made
    // in a loop would otherwise pile up for good.
    tx.execute(
        &format!("DELETE FROM api_keys WHERE user_id = ?1 AND {RUN_OUT} AND id NOT IN (SELECT id FROM api_keys WHERE user_id = ?1 AND {RUN_OUT} ORDER BY expires_at DESC, id DESC LIMIT ?3)"),
        params![uid, now, MAX_KEYS_PER_USER],
    )?;
    let (token, hash) = auth::new_secret();
    tx.execute(
        "INSERT INTO api_keys(token_hash, user_id, name, permissions, everyone, ip_allow, ip_deny, starts_at, expires_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![hash, uid, asked.name, json!(asked.grant.can.names()).to_string(), asked.grant.everyone, json!(asked.ip_allow).to_string(), json!(asked.ip_deny).to_string(), asked.starts_at, asked.expires_at, now],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(Some((id, token)))
}

/// `POST /api/keys`: a new key for the caller, its secret shown this once.
pub async fn create(State(app): State<App>, user: AuthUser, Json(body): Json<KeyBody>) -> Result<axum::response::Response, FormError> {
    user.session_only()?;
    let now = db::now();
    let asked = check(&body, &user, now)?;
    let settings = app.settings();
    let made = app
        .db
        .call(move |c| {
            let Some((id, token)) = create_key_in(c, &user.id, &asked, now)? else { return Ok(None) };
            let mut key = one_in(c, &settings, &user.id, id)?;
            let detail = json!({ "name": key["name"], "permissions": key["permissions"], "people": key["people"], "ip_allow": key["ip_allow"], "ip_deny": key["ip_deny"],
                                 "starts_at": key["starts_at"], "expires_at": key["expires_at"] });
            audit::record_quietly(c, &audit::Entry::new("key_created", Actor::from(&user)).target(id.to_string()).detail(detail));
            key["key"] = token.into();
            Ok(Some(key))
        })
        .await?
        .ok_or_else(too_many)?;
    Ok((StatusCode::CREATED, Json(made)).into_response())
}

/// Why a key was not changed.
#[derive(Debug, PartialEq)]
enum Unchanged {
    NotFound,
    /// Somebody else's, which an administrator sees and may revoke.
    NotTheirs,
    /// It opens the calendar alone, so its secret stands in an address somewhere.
    Calendar,
    TooMany,
}

impl From<Unchanged> for FormError {
    fn from(u: Unchanged) -> FormError {
        match u {
            Unchanged::NotFound => ApiError::not_found("Key").into(),
            Unchanged::NotTheirs => ApiError::new(StatusCode::FORBIDDEN, t("server.keys.maker_only", &[])).into(),
            Unchanged::Calendar => FormError::at("permissions", t("server.keys.calendar_stays", &[])),
            Unchanged::TooMany => too_many().into(),
        }
    }
}

/// The key `id` if it is `uid`'s; an administrator is told that it is somebody else's, anybody else that there is none.
fn theirs(c: &Connection, id: i64, uid: &str, admin: bool) -> Result<std::result::Result<(), Unchanged>> {
    let owner: Option<String> = c.query_row("SELECT user_id FROM api_keys WHERE id = ?1 AND revoked_at IS NULL", [id], |r| r.get(0)).optional()?;
    Ok(match owner {
        Some(o) if o == uid => Ok(()),
        Some(_) if admin => Err(Unchanged::NotTheirs),
        _ => Err(Unchanged::NotFound),
    })
}

/// What a key may be changed in, as it was and as it is: the audit's and the comparison's one view of it.
fn changeable(key: &Value) -> Value {
    json!({ "name": key["name"], "permissions": key["permissions"], "people": key["people"], "ip_allow": key["ip_allow"], "ip_deny": key["ip_deny"], "starts_at": key["starts_at"], "expires_at": key["expires_at"] })
}

fn update_key_in(c: &mut Connection, settings: &Settings, user: &AuthUser, id: i64, asked: &Asked, now: i64) -> Result<std::result::Result<Value, Unchanged>> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Err(why) = theirs(&tx, id, &user.id, user.is_admin)? {
        return Ok(Err(why));
    }
    let before = one_in(&tx, settings, &user.id, id)?;
    let was = Grants::parse(before["permissions"].as_array().into_iter().flatten().filter_map(Value::as_str)).unwrap_or_default();
    if was.is_calendar_alone() && !asked.grant.can.is_calendar_alone() {
        return Ok(Err(Unchanged::Calendar));
    }
    // One that had run out counts among the live ones again.
    if run_out(before["expires_at"].as_i64(), now) && !may_mint(live_keys(&tx, &user.id, now)?) {
        return Ok(Err(Unchanged::TooMany));
    }
    tx.execute(
        "UPDATE api_keys SET name = ?2, permissions = ?3, everyone = ?4, ip_allow = ?5, ip_deny = ?6, starts_at = ?7, expires_at = ?8 WHERE id = ?1",
        params![id, asked.name, json!(asked.grant.can.names()).to_string(), asked.grant.everyone, json!(asked.ip_allow).to_string(), json!(asked.ip_deny).to_string(), asked.starts_at, asked.expires_at],
    )?;
    let changed = audit::changed_keys(&changeable(&before), &changeable(&one_in(&tx, settings, &user.id, id)?));
    if !changed.is_empty() {
        tx.execute("UPDATE api_keys SET updated_at = ?2 WHERE id = ?1", params![id, now])?;
        audit::record_quietly(&tx, &audit::Entry::new("key_changed", Actor::from(user)).target(id.to_string()).detail(json!({ "name": asked.name, "changed": changed })));
    }
    let after = one_in(&tx, settings, &user.id, id)?;
    tx.commit()?;
    Ok(Ok(after))
}

/// `PUT /api/keys/{id}`: what a key may do, whole. Its maker's alone, and at once: the next request with it is judged by
/// this, and so is a live connection it opened.
pub async fn update(State(app): State<App>, user: AuthUser, Path(id): Path<i64>, Json(body): Json<KeyBody>) -> FormResult {
    user.session_only()?;
    // Whose it is comes before what is asked of it, or a key that is not there is a form filled in wrongly.
    let (uid, admin) = (user.id.clone(), user.is_admin);
    app.db.call(move |c| theirs(c, id, &uid, admin)).await??;
    let now = db::now();
    let asked = check(&body, &user, now)?;
    let settings = app.settings();
    let key = app.db.call(move |c| update_key_in(c, &settings, &user, id, &asked, now)).await??;
    app.live_feed.recheck_key(id);
    Ok(Json(key))
}

fn roll_key_in(c: &mut Connection, settings: &Settings, user: &AuthUser, id: i64, now: i64) -> Result<std::result::Result<Value, Unchanged>> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Err(why) = theirs(&tx, id, &user.id, user.is_admin)? {
        return Ok(Err(why));
    }
    let (token, hash) = auth::new_secret();
    tx.execute("UPDATE api_keys SET token_hash = ?2, rolled_at = ?3 WHERE id = ?1", params![id, hash, now])?;
    let mut key = one_in(&tx, settings, &user.id, id)?;
    audit::record_quietly(&tx, &audit::Entry::new("key_rolled", Actor::from(user)).target(id.to_string()).detail(json!({ "name": key["name"] })));
    tx.commit()?;
    key["key"] = token.into();
    Ok(Ok(key))
}

/// `POST /api/keys/{id}/roll`: a new secret for the same key. The old one stops at once, live connections included.
pub async fn roll(State(app): State<App>, user: AuthUser, Path(id): Path<i64>) -> FormResult {
    user.session_only()?;
    let settings = app.settings();
    let key = app.db.call(move |c| roll_key_in(c, &settings, &user, id, db::now())).await??;
    app.live_feed.recheck_key(id);
    Ok(Json(key))
}

/// Revoke `id` if it is `uid`'s, or anyone's for an administrator. The row goes: a revoked key opens nothing either way,
/// the audit log keeps the record, and kept rows piled up for good when keys were made and revoked in a loop.
fn revoke_in(c: &Connection, id: i64, uid: &str, admin: bool, actor: Actor) -> anyhow::Result<bool> {
    let owned: Option<(String, String)> = c
        .query_row("SELECT user_id, name FROM api_keys WHERE id = ?1 AND revoked_at IS NULL", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((owner, name)) = owned.filter(|(owner, _)| admin || owner == uid) else { return Ok(false) };
    c.execute("DELETE FROM api_keys WHERE id = ?1", [id])?;
    audit::record_quietly(c, &audit::Entry::new("key_revoked", actor).target(id.to_string()).detail(json!({ "name": name, "owner_id": owner })));
    Ok(true)
}

/// `DELETE /api/keys/{id}`: revoke one's own key, or anyone's as an administrator. A key that is not
/// the caller's to see is not there.
pub async fn revoke(State(app): State<App>, user: AuthUser, Path(id): Path<i64>) -> ApiResult {
    user.session_only()?;
    let actor = Actor::from(&user);
    let (uid, admin) = (user.id.clone(), user.is_admin);
    let done = app.db.call(move |c| revoke_in(c, id, &uid, admin, actor)).await?;
    if !done {
        return Err(ApiError::not_found("Key"));
    }
    // A live connection opened with this key closes now rather than at its next look; nobody else's is asked.
    app.live_feed.recheck_key(id);
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- templates of one's own

/// Templates one person may keep.
pub const MAX_TEMPLATES_PER_USER: i64 = 20;

/// A template as a form describes it: what a key made from it starts with. It opens nothing itself.
#[derive(Deserialize, Default, Clone)]
pub struct TemplateBody {
    #[serde(default)]
    name: String,
    #[serde(default)]
    permissions: Vec<String>,
    people: Option<String>,
}

/// The same, checked.
#[derive(Debug, PartialEq)]
pub struct Template {
    name: String,
    grant: KeyGrant,
}

/// What a template may be: a name, known permissions, whose data. Not whether its maker holds them: a key made from it is
/// checked when it is made (`check`), and a template outlives a permission taken away and given back.
pub fn check_template(body: &TemplateBody) -> Result<Template, FormError> {
    let name = named(&body.name, "server.keys.template_name")?;
    Ok(Template { name: name.to_string(), grant: KeyGrant { can: named_permissions(&body.permissions)?, everyone: named_people(body.people.as_deref())? } })
}

/// One person's templates, by name. What a row holds that this FinStats does not know (a backup of a newer one) is left out.
fn templates_in(c: &Connection, uid: &str) -> Result<Vec<Value>> {
    let mut s = c.prepare("SELECT id, name, permissions, everyone, created_at FROM key_templates WHERE user_id = ?1 ORDER BY name COLLATE NOCASE, id")?;
    let rows = s.query_map([uid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, bool>(3)?, r.get::<_, i64>(4)?)))?;
    let mut out = vec![];
    for row in rows {
        let (id, name, stored, everyone, created_at) = row?;
        let names: Vec<String> = serde_json::from_str(&stored).unwrap_or_default();
        let known = names.iter().map(String::as_str).filter(|n| Grants::parse([*n]).is_ok());
        let can = Grants::parse(known).unwrap_or_default();
        out.push(json!({ "id": id, "name": name, "permissions": can.names(), "people": grants::people(everyone), "created_at": created_at }));
    }
    Ok(out)
}

/// Keep a template for `uid`: its id, or `None` when they keep as many as one person may. One of the same name is replaced.
fn save_template_in(c: &mut Connection, uid: &str, template: &Template, now: i64) -> Result<Option<i64>> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let names = json!(template.grant.can.names()).to_string();
    let had: Option<i64> = tx.query_row("SELECT id FROM key_templates WHERE user_id = ?1 AND name = ?2", params![uid, template.name], |r| r.get(0)).optional()?;
    let id = match had {
        Some(id) => {
            tx.execute("UPDATE key_templates SET permissions = ?2, everyone = ?3 WHERE id = ?1", params![id, names, template.grant.everyone])?;
            id
        }
        None => {
            let kept: i64 = tx.query_row("SELECT COUNT(*) FROM key_templates WHERE user_id = ?1", [uid], |r| r.get(0))?;
            if kept >= MAX_TEMPLATES_PER_USER {
                return Ok(None);
            }
            tx.execute("INSERT INTO key_templates(user_id, name, permissions, everyone, created_at) VALUES (?1, ?2, ?3, ?4, ?5)", params![uid, template.name, names, template.grant.everyone, now])?;
            tx.last_insert_rowid()
        }
    };
    tx.commit()?;
    Ok(Some(id))
}

/// Remove `id` if it is `uid`'s. Somebody else's is not there.
fn remove_template_in(c: &Connection, id: i64, uid: &str) -> Result<bool> {
    Ok(c.execute("DELETE FROM key_templates WHERE id = ?1 AND user_id = ?2", params![id, uid])? > 0)
}

/// `POST /api/keys/templates`: keep a template of one's own, to start keys from. One of the same name is replaced.
pub async fn save_template(State(app): State<App>, user: AuthUser, Json(body): Json<TemplateBody>) -> Result<axum::response::Response, FormError> {
    user.session_only()?;
    let template = check_template(&body)?;
    let kept = app
        .db
        .call(move |c| {
            let Some(id) = save_template_in(c, &user.id, &template, db::now())? else { return Ok(None) };
            Ok(templates_in(c, &user.id)?.into_iter().find(|t| t["id"] == id))
        })
        .await?
        .ok_or_else(|| ApiError::bad_request(t("server.keys.too_many_templates", &[("max", MAX_TEMPLATES_PER_USER.into())])))?;
    Ok((StatusCode::CREATED, Json(kept)).into_response())
}

/// `DELETE /api/keys/templates/{id}`: remove one of one's own templates. Keys made from it stay as they are.
pub async fn remove_template(State(app): State<App>, user: AuthUser, Path(id): Path<i64>) -> ApiResult {
    user.session_only()?;
    if !app.db.call(move |c| remove_template_in(c, id, &user.id)).await? {
        return Err(ApiError::not_found("Template"));
    }
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Perms;

    fn conn() -> Connection {
        let c = crate::db::test_conn();
        c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alice', 1, 1), ('u2', 'bob', 0, 1), ('u3', 'carol', 0, 1)").unwrap();
        c
    }
    fn open() -> Settings {
        Settings { allow_user_login: true, ..Default::default() }
    }
    fn user(credential: Credential) -> AuthUser {
        AuthUser { id: "u2".into(), name: "bob".into(), is_admin: false, perms: Perms::default(), credential, ip: None }
    }
    fn bob() -> AuthUser {
        user(Credential::Session)
    }
    fn alice() -> AuthUser {
        AuthUser { id: "u1".into(), name: "alice".into(), is_admin: true, perms: Perms::ALL, ..bob() }
    }
    const NOW: i64 = 1_000_000;

    fn body(v: Value) -> KeyBody {
        let mut whole = json!({ "name": "laptop", "permissions": ["activity:read"], "people": "me" });
        for (k, v) in v.as_object().unwrap() {
            whole[k] = v.clone();
        }
        serde_json::from_value(whole).unwrap()
    }
    fn asked(v: Value) -> Asked {
        check(&body(v), &alice(), NOW).map_err(|e| e.error.1).unwrap()
    }
    fn made(c: &mut Connection, uid: &str, v: Value) -> i64 {
        create_key_in(c, uid, &asked(v), NOW).unwrap().unwrap().0
    }
    /// Which field a form was refused for.
    fn refused(v: Value, who: &AuthUser) -> Option<&'static str> {
        let e = check(&body(v.clone()), who, NOW).err().unwrap_or_else(|| panic!("{v} was taken"));
        assert_eq!(e.error.0, StatusCode::BAD_REQUEST);
        assert!(!e.error.1.contains("server."), "{}", e.error.1);
        e.field
    }
    fn audited(c: &Connection, kind: &str) -> Vec<Value> {
        let mut s = c.prepare("SELECT detail FROM audit WHERE kind = ?1 ORDER BY id").unwrap();
        s.query_map([kind], |r| Ok(serde_json::from_str(&r.get::<_, String>(0)?).unwrap())).unwrap().map(Result::unwrap).collect()
    }

    #[test]
    fn concurrent_creates_obey_the_cap() {
        let dir = std::env::temp_dir().join(format!("finstats-cap-keys-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = db::Db::open(&dir.join("finstats.db")).unwrap();
        db.conn().unwrap().execute("INSERT INTO users(id, name, updated_at) VALUES ('ub', 'bob', 1)", []).unwrap();
        for _ in 0..MAX_KEYS_PER_USER - 1 {
            assert!(create_key_in(&mut db.conn().unwrap(), "ub", &asked(json!({})), NOW).unwrap().is_some());
        }
        let connections: Vec<_> = (0..6).map(|_| db.conn().unwrap()).collect();
        drop(connections);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(64));
        let threads: Vec<_> = (0..64)
            .map(|_| {
                let (db, barrier) = (db.clone(), barrier.clone());
                std::thread::spawn(move || {
                    barrier.wait();
                    create_key_in(&mut db.conn().unwrap(), "ub", &asked(json!({})), NOW).unwrap().is_some()
                })
            })
            .collect();
        assert_eq!(threads.into_iter().map(|t| usize::from(t.join().unwrap())).sum::<usize>(), 1);
        let count: i64 = db.conn().unwrap().query_row("SELECT COUNT(*) FROM api_keys", [], |r| r.get(0)).unwrap();
        assert_eq!(count, MAX_KEYS_PER_USER);
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The moment a key runs out is the same wherever it is asked: in SQL, where keys are counted, cleared away and
    /// opened, and for one already read, where one is given more time.
    #[test]
    fn a_key_has_run_out_at_the_same_moment_in_sql_as_for_one_already_read() {
        let c = conn();
        for (end, gone) in [(None, false), (Some(NOW + 1), false), (Some(NOW), true), (Some(NOW - 1), true), (Some(i64::MIN), true), (Some(i64::MAX), false)] {
            let in_sql: bool = c.query_row(&format!("SELECT {RUN_OUT} FROM (SELECT ?1 AS expires_at, ?2 AS now)"), params![end, NOW], |r| r.get(0)).unwrap();
            assert_eq!((in_sql, run_out(end, NOW)), (gone, gone), "{end:?}");
            let live: bool = c.query_row(&format!("SELECT NOT {RUN_OUT} FROM (SELECT ?1 AS expires_at, ?2 AS now)"), params![end, NOW], |r| r.get(0)).unwrap();
            assert_eq!(live, !gone, "{end:?}: a key is live or it has run out");
        }
    }

    #[test]
    fn a_key_cannot_make_change_or_revoke_keys() {
        // A leaked key must not be able to mint its own successors: managing keys takes a signed-in browser.
        assert!(bob().session_only().is_ok());
        let refused = user(Credential::Key { id: 1, grant: KeyGrant::everything() }).session_only().unwrap_err();
        assert_eq!((refused.0, refused.1), (StatusCode::FORBIDDEN, t("server.keys.session_needed", &[])));
    }

    // ---- templates of one's own

    fn template(v: Value) -> TemplateBody {
        let mut whole = json!({ "name": "Dashboards", "permissions": ["activity:read", "library:read"], "people": "me" });
        for (k, v) in v.as_object().unwrap() {
            whole[k] = v.clone();
        }
        serde_json::from_value(whole).unwrap()
    }
    fn kept(c: &mut Connection, uid: &str, v: Value) -> Option<i64> {
        save_template_in(c, uid, &check_template(&template(v)).map_err(|e| e.error.1).unwrap(), NOW).unwrap()
    }

    #[test]
    fn a_template_is_kept_listed_and_removed_by_its_owner_alone() {
        let mut c = conn();
        let id = kept(&mut c, "u2", json!({})).unwrap();
        assert_eq!(templates_in(&c, "u2").unwrap(), vec![json!({ "id": id, "name": "Dashboards", "permissions": ["activity:read", "library:read"], "people": "me", "created_at": NOW })]);
        assert!(templates_in(&c, "u1").unwrap().is_empty(), "somebody else's templates are listed");
        assert!(!remove_template_in(&c, id, "u1").unwrap(), "somebody else removed it");
        assert!(remove_template_in(&c, id, "u2").unwrap());
        assert!(templates_in(&c, "u2").unwrap().is_empty());
        assert!(!remove_template_in(&c, id, "u2").unwrap(), "gone is gone");
    }

    /// Saving under a name there is replaces it: the same template, with what it holds now.
    #[test]
    fn a_template_saved_again_under_its_name_is_replaced() {
        let mut c = conn();
        let id = kept(&mut c, "u2", json!({})).unwrap();
        let again = kept(&mut c, "u2", json!({ "permissions": ["watchlist:edit"], "people": "everyone" })).unwrap();
        assert_eq!(again, id);
        let list = templates_in(&c, "u2").unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!((&list[0]["permissions"], &list[0]["people"]), (&json!(["watchlist:edit"]), &json!("everyone")));
        // The same name is somebody else's own template.
        assert_ne!(kept(&mut c, "u3", json!({})).unwrap(), id);
    }

    #[test]
    fn at_most_twenty_templates_per_person() {
        let mut c = conn();
        for n in 0..MAX_TEMPLATES_PER_USER {
            assert!(kept(&mut c, "u2", json!({ "name": format!("Template {n}") })).is_some());
        }
        assert!(kept(&mut c, "u2", json!({ "name": "One more" })).is_none());
        assert!(kept(&mut c, "u2", json!({ "name": "Template 3", "permissions": ["recap:read"] })).is_some(), "one there is can still be replaced");
        assert!(kept(&mut c, "u3", json!({ "name": "One more" })).is_some(), "somebody else's templates are theirs");
    }

    #[test]
    fn a_template_is_refused_for_what_a_key_would_be() {
        let refused = |v: Value| {
            let e = check_template(&template(v.clone())).err().unwrap_or_else(|| panic!("{v} was taken"));
            assert_eq!(e.error.0, StatusCode::BAD_REQUEST);
            assert!(!e.error.1.contains("server."), "{}", e.error.1);
            e.field
        };
        assert_eq!(refused(json!({ "name": "  " })), Some("name"));
        assert_eq!(refused(json!({ "name": "x".repeat(61) })), Some("name"));
        assert_eq!(refused(json!({ "permissions": [] })), Some("permissions"));
        assert_eq!(refused(json!({ "permissions": ["time_travel:edit"] })), Some("permissions"));
        assert_eq!(refused(json!({ "people": "nobody" })), Some("people"));
        assert_eq!(refused(json!({ "people": null })), Some("people"));
        // What a template holds is not what its maker holds: it opens nothing by itself, and a key made from it is checked.
        assert!(check_template(&template(json!({ "permissions": ["backups:edit"], "people": "everyone" }))).is_ok());
    }

    /// A row from a backup of a newer FinStats, or one somebody wrote by hand: what is not known here is left out.
    #[test]
    fn a_template_holding_what_this_version_does_not_know_is_read_without_it() {
        let c = conn();
        c.execute_batch(
            r#"INSERT INTO key_templates(user_id, name, permissions, everyone, created_at) VALUES ('u2', 'Newer', '["activity:read","time_travel:edit"]', 0, 5), ('u2', 'Not a list', '{"a":1}', 1, 5), ('u2', 'Not JSON', 'x', 0, 5)"#,
        )
        .unwrap();
        let read: Vec<(Value, Value)> = templates_in(&c, "u2").unwrap().into_iter().map(|t| (t["name"].clone(), t["permissions"].clone())).collect();
        assert_eq!(read, vec![(json!("Newer"), json!(["activity:read"])), (json!("Not a list"), json!([])), (json!("Not JSON"), json!([]))]);
    }

    #[test]
    fn at_most_twenty_live_keys_per_person() {
        let mut c = conn();
        let ids: Vec<i64> = (0..MAX_KEYS_PER_USER).map(|_| made(&mut c, "u2", json!({ "expires_at": NOW + 500 }))).collect();
        assert_eq!(live_keys(&c, "u2", NOW).unwrap(), MAX_KEYS_PER_USER);
        assert!(create_key_in(&mut c, "u2", &asked(json!({})), NOW).unwrap().is_none());
        assert!(create_key_in(&mut c, "u3", &asked(json!({})), NOW).unwrap().is_some(), "somebody else's keys are theirs");
        // One that ran out no longer counts, so another is made, and then it is not given more time over the twenty.
        c.execute("UPDATE api_keys SET expires_at = ?2 WHERE id = ?1", params![ids[0], NOW - 1]).unwrap();
        made(&mut c, "u2", json!({}));
        assert_eq!(update_key_in(&mut c, &open(), &bob(), ids[0], &asked(json!({})), NOW).unwrap(), Err(Unchanged::TooMany), "a twenty-first came back to life");
        c.execute("DELETE FROM api_keys WHERE id = ?1", [ids[1]]).unwrap();
        assert!(update_key_in(&mut c, &open(), &bob(), ids[0], &asked(json!({})), NOW).unwrap().is_ok());
    }

    /// An expiry may be a second away, so keys made in a loop, each running out before the next, would pile up for good.
    #[test]
    fn keys_that_ran_out_do_not_pile_up() {
        let mut c = conn();
        for i in 0..60 {
            create_key_in(&mut c, "u2", &asked(json!({ "name": format!("k{i}"), "expires_at": NOW + 1 })), NOW + i * 10).unwrap().unwrap();
        }
        let kept: Vec<String> = c.prepare("SELECT name FROM api_keys ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(kept.len() as i64, MAX_KEYS_PER_USER + 1);
        assert_eq!(kept.last().map(String::as_str), Some("k59"));
    }

    /// A revoked key was kept for good, and anybody signed in could make and revoke keys in a loop: a row each time, never
    /// taken away. A revoked key opens nothing whether its row is there or not, and the audit log keeps its record.
    #[test]
    fn a_revoked_key_is_gone() {
        let mut c = conn();
        let id = made(&mut c, "u2", json!({}));
        assert!(!revoke_in(&c, id, "u3", false, Actor::default()).unwrap(), "somebody else's key");
        assert!(revoke_in(&c, id, "u2", false, Actor::default()).unwrap());
        assert_eq!(c.query_row("SELECT COUNT(*) FROM api_keys", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(audited(&c, "key_revoked").len(), 1);
        assert!(!revoke_in(&c, id, "u2", false, Actor::default()).unwrap(), "revoked already");
    }

    /// Every refusal of the form says which of its fields it is about.
    #[test]
    fn a_form_is_refused_for_a_field_it_names() {
        let a = alice();
        assert_eq!(asked(json!({ "name": "  laptop " })).name, "laptop");
        for name in ["", "   ", &"x".repeat(61)] {
            assert_eq!(refused(json!({ "name": name }), &a), Some("name"));
        }
        for permissions in [json!([]), json!(["activity:write"]), json!(["activity:read", "nothing:read"]), json!(["audit:edit"])] {
            assert_eq!(refused(json!({ "permissions": permissions }), &a), Some("permissions"));
        }
        for people in [json!(null), json!("everybody"), json!("")] {
            assert_eq!(refused(json!({ "people": people }), &a), Some("people"));
        }
        for list in ["ip_allow", "ip_deny"] {
            for bad in [json!(["nas"]), json!(["192.168.1.0/33"]), json!(["192.168.1.10", "10.0.0.0/8/8"]), json!((0..21).map(|i| format!("10.0.0.{i}")).collect::<Vec<_>>())] {
                assert_eq!(refused(json!({ list: bad }), &a), Some(list));
            }
            assert!(check(&body(json!({ list: (0..20).map(|i| format!("10.0.0.{i}")).collect::<Vec<_>>() })), &a, NOW).is_ok());
        }
        assert_eq!(refused(json!({ "starts_at": NOW + FURTHEST_S + 1 }), &a), Some("starts_at"));
        for (starts_at, expires_at) in [(None, NOW), (None, NOW - 5), (None, i64::MIN), (Some(NOW + 100), NOW + 100), (Some(NOW + 100), NOW + 50), (None, NOW + FURTHEST_S + 1), (None, i64::MAX)] {
            assert_eq!(refused(json!({ "starts_at": starts_at, "expires_at": expires_at }), &a), Some("expires_at"), "{starts_at:?} {expires_at}");
        }
        assert!(check(&body(json!({ "starts_at": NOW - 100, "expires_at": NOW + FURTHEST_S })), &a, NOW).is_ok());
    }

    /// A key holds no more than its maker when it is made: what they have not, they cannot give.
    #[test]
    fn nobody_gives_a_key_what_they_do_not_hold() {
        for p in ["activity:edit", "addresses:read", "server:read", "settings:read", "audit:read", "backups:edit"] {
            assert_eq!(refused(json!({ "permissions": ["recap:read", p] }), &bob()), Some("permissions"), "{p}");
        }
        assert_eq!(refused(json!({ "people": "everyone" }), &bob()), Some("people"));
        // What is about everybody means nothing over one's own data, whoever asks.
        for p in ["backups:edit", "audit:read", "access:read", "security:read", "imports:edit", "library:edit"] {
            assert_eq!(refused(json!({ "permissions": [p] }), &alice()), Some("permissions"), "{p}");
            assert!(check(&body(json!({ "permissions": [p], "people": "everyone" })), &alice(), NOW).is_ok(), "{p}");
        }
        // Somebody who manages FinStats without seeing everybody cannot give a key an import, which is everybody's.
        // (Nor import themselves: `auth::Historian`.)
        let manager = AuthUser { perms: Perms { manage: true, ..Default::default() }, ..bob() };
        assert_eq!(refused(json!({ "permissions": ["imports:edit"] }), &manager), Some("permissions"));
        assert!(check(&body(json!({ "permissions": ["activity:edit", "settings:edit"] })), &manager, NOW).is_ok());
    }

    #[test]
    fn a_key_is_told_of_whole_and_never_its_secret() {
        let mut c = conn();
        c.execute_batch(r#"INSERT INTO user_permissions(user_id, permissions, updated_at) VALUES ('u2', '["see_everyone","see_server"]', 1)"#).unwrap();
        let id = made(&mut c, "u2", json!({ "permissions": ["server:read", "activity:read", "activity:edit"], "people": "everyone", "ip_allow": ["192.168.1.7/24"], "starts_at": 5, "expires_at": NOW + 50 }));
        let theirs = made(&mut c, "u3", json!({}));
        let keys = keys_in(&c, &open(), "u2", Some("u2"), None).unwrap();
        assert_eq!(keys.len(), 1, "carol's is carol's");
        assert_eq!(
            keys[0],
            json!({ "id": id, "name": "laptop", "permissions": ["activity:edit", "server:read"], "people": "everyone", "ip_allow": ["192.168.1.0/24"], "ip_deny": [],
                    "created_at": NOW, "updated_at": null, "rolled_at": null, "starts_at": 5, "expires_at": NOW + 50, "last_used_at": null, "last_used_ip": null,
                    "user_id": "u2", "user_name": "bob", "has_image": false, "mine": true, "lost": ["activity:edit"] })
        );
        assert_eq!(keys_in(&c, &open(), "u1", None, None).unwrap().iter().map(|k| (k["id"].as_i64().unwrap(), k["mine"] == true)).collect::<Vec<_>>(), [(theirs, false), (id, false)]);
        // What the maker loses is said of the key: everybody's data too, and everything once they may not sign in.
        c.execute_batch("DELETE FROM user_permissions").unwrap();
        assert_eq!(one_in(&c, &open(), "u2", id).unwrap()["lost"], json!(["activity:edit", "server:read", "everyone"]));
        assert_eq!(one_in(&c, &Settings::default(), "u3", theirs).unwrap()["lost"], json!(["activity:read"]));
        c.execute_batch("UPDATE users SET is_disabled = 1 WHERE id = 'u3'").unwrap();
        assert_eq!(one_in(&c, &open(), "u3", theirs).unwrap()["lost"], json!(["activity:read"]));
    }

    #[test]
    fn a_change_is_whole_its_makers_alone_and_written_down() {
        let mut c = conn();
        let id = made(&mut c, "u2", json!({ "ip_deny": ["10.0.0.1"] }));
        let next = asked(json!({ "name": "server", "permissions": ["recap:read", "activity:read"], "expires_at": NOW + 90 }));
        let carol = AuthUser { id: "u3".into(), ..bob() };
        assert_eq!(update_key_in(&mut c, &open(), &carol, id, &next, NOW).unwrap(), Err(Unchanged::NotFound));
        assert_eq!(update_key_in(&mut c, &open(), &alice(), id, &next, NOW).unwrap(), Err(Unchanged::NotTheirs), "an administrator revokes, and does not edit");
        assert_eq!(update_key_in(&mut c, &open(), &bob(), 99, &next, NOW).unwrap(), Err(Unchanged::NotFound));
        let key = update_key_in(&mut c, &open(), &bob(), id, &next, NOW + 1).unwrap().unwrap();
        assert_eq!((&key["name"], &key["permissions"], &key["ip_deny"], &key["expires_at"], &key["updated_at"]), (&json!("server"), &json!(["activity:read", "recap:read"]), &json!([]), &json!(NOW + 90), &json!(NOW + 1)));
        let said = audited(&c, "key_changed");
        assert_eq!(said.len(), 1);
        let keys: Vec<&str> = said[0]["changed"].as_array().unwrap().iter().map(|x| x["key"].as_str().unwrap()).collect();
        assert_eq!(keys, ["expires_at", "ip_deny", "name", "permissions"]);
        assert_eq!(said[0]["changed"][3], json!({ "key": "permissions", "from": ["activity:read"], "to": ["activity:read", "recap:read"] }));
        // The same again changes nothing, and says nothing.
        let again = update_key_in(&mut c, &open(), &bob(), id, &next, NOW + 9).unwrap().unwrap();
        assert_eq!((&again["updated_at"], audited(&c, "key_changed").len()), (&json!(NOW + 1), 1));
    }

    /// A calendar's key stands in an address, and every log on the way has it: made into more, whoever read one of them
    /// would hold it.
    #[test]
    fn a_calendar_key_is_never_made_into_more() {
        let mut c = conn();
        let id = made(&mut c, "u2", json!({ "permissions": ["calendar:read"] }));
        for more in [json!(["calendar:read", "activity:read"]), json!(["activity:read"])] {
            assert_eq!(update_key_in(&mut c, &open(), &bob(), id, &asked(json!({ "permissions": more })), NOW).unwrap(), Err(Unchanged::Calendar));
        }
        assert!(update_key_in(&mut c, &open(), &bob(), id, &asked(json!({ "permissions": ["calendar:read"], "name": "phone" })), NOW).unwrap().is_ok());
        assert_eq!(FormError::from(Unchanged::Calendar).field, Some("permissions"));
        assert_eq!(FormError::from(Unchanged::TooMany).field, None);
    }

    #[test]
    fn a_rolled_key_is_the_same_key_with_another_secret() {
        let mut c = conn();
        let (id, old) = create_key_in(&mut c, "u2", &asked(json!({})), NOW).unwrap().unwrap();
        assert_eq!(roll_key_in(&mut c, &open(), &alice(), id, NOW).unwrap().err(), Some(Unchanged::NotTheirs));
        let key = roll_key_in(&mut c, &open(), &bob(), id, NOW + 5).unwrap().unwrap();
        let new = key["key"].as_str().unwrap().to_string();
        assert!(auth::looks_like_key(&new) && new != old);
        assert_eq!((&key["id"], &key["rolled_at"], &key["created_at"]), (&json!(id), &json!(NOW + 5), &json!(NOW)));
        let opens = |token: &str| auth::resolve_key_in(&c, &open(), token, NOW + 5, &Default::default(), grants::route("GET", "/activity")).unwrap().is_ok();
        assert!(opens(&new) && !opens(&old), "the old secret stops at once");
        assert_eq!(audited(&c, "key_rolled"), [json!({ "name": "laptop" })]);
        let text: String = c.query_row("SELECT group_concat(detail) || group_concat(target) FROM audit", [], |r| r.get(0)).unwrap();
        assert!(!text.contains("fs_"), "{text}");
    }

    /// Through a key, everybody's keys are an administrator's only when that key is for everybody.
    #[tokio::test]
    async fn the_list_is_ones_own_through_a_key_for_ones_own_data() {
        let app = crate::state::test_app();
        app.db
            .call(|c| {
                c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alice', 1, 1), ('u2', 'bob', 0, 1)")?;
                made(c, "u1", json!({}));
                made(c, "u2", json!({}));
                Ok(())
            })
            .await
            .unwrap();
        let count = async |u: AuthUser| list(State(app.clone()), u).await.unwrap().0["keys"].as_array().unwrap().len();
        assert_eq!(count(alice()).await, 2);
        let grant = KeyGrant { everyone: false, ..KeyGrant::everything() };
        let through = AuthUser { perms: Perms { see_everyone: false, ..Perms::ALL }, credential: Credential::Key { id: 1, grant }, ..alice() };
        assert_eq!(count(through).await, 1);
        assert_eq!(count(bob()).await, 1);
    }
}
