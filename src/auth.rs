//! Sign-in with Jellyfin credentials.
//!
//! FinStats never stores passwords. A login is forwarded to Jellyfin's
//! `AuthenticateByName`; on success we mint our own opaque session token (stored
//! hashed) and immediately end the Jellyfin session the check created.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, FromRequestParts, MatchedPath, State};
use axum::http::header::{AUTHORIZATION, COOKIE, HOST, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rand::Rng;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::addresses::{Bad, Filter, Range, canonical};
use crate::audit::{self, Actor};
use crate::db::rusqlite::{Connection, OptionalExtension, params};
use crate::db::{self};
use crate::grants::{self, Group, KeyGrant, Level, Route};
use crate::jellyfin::{self, AuthError};
use crate::state::{ApiError, ApiResult, App, JfConfig};

const COOKIE_NAME: &str = "finstats_session";
/// The session's cookie on https: the `__Host-` prefix makes a browser take it only from this host, Secure, for the whole
/// path, so a host on a sibling name cannot set one of its own for this one to read first.
const HOST_COOKIE_NAME: &str = "__Host-finstats_session";
const SESSION_TTL_S: i64 = 30 * 86_400;
/// An API key is `fs_` and 64 hex characters: recognisable in a log, greppable in a leak, and a token
/// of any other shape never reaches the database.
pub const KEY_PREFIX: &str = "fs_";
const KEY_LEN: usize = 3 + 64;
/// How often a key's last use is written down: once a minute, not once a request.
const KEY_TOUCH_S: i64 = 60;
/// How often one key's refusals by address are written down.
const REFUSED_EVERY_S: i64 = 3600;
const MAX_ATTEMPTS: u32 = 10;
const ATTEMPT_WINDOW_S: i64 = 300;

/// Permission keys an administrator can grant. `sign_in` lets one user in while sign-in
/// for everyone is off; the rest widen what a signed-in user may see or do.
pub const SIGN_IN: &str = "sign_in";
pub const GRANTABLE: [&str; 7] = [SIGN_IN, "see_everyone", "see_network", "see_server", "see_downloads", "notify", "manage"];

/// What this request may see and do. Jellyfin administrators always hold everything.
/// The year recap is not covered: it stays personal whatever is granted.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Perms {
    /// Other people's activity and statistics, the user list, every live stream.
    pub see_everyone: bool,
    /// IP addresses, device ids, local/remote.
    pub see_network: bool,
    pub see_downloads: bool,
    /// The Server page, the server log, failed sign-ins and file paths.
    pub see_server: bool,
    /// May have notification destinations of their own, and be sent what they are allowed to see.
    pub notify: bool,
    /// Settings, tasks, imports and deleting plays.
    pub manage: bool,
}

impl Perms {
    pub const ALL: Perms = Perms { see_everyone: true, see_network: true, see_server: true, see_downloads: true, notify: true, manage: true };

    /// What both hold.
    pub fn and(self, o: Perms) -> Perms {
        Perms {
            see_everyone: self.see_everyone && o.see_everyone,
            see_network: self.see_network && o.see_network,
            see_server: self.see_server && o.see_server,
            see_downloads: self.see_downloads && o.see_downloads,
            notify: self.notify && o.notify,
            manage: self.manage && o.manage,
        }
    }

    /// Whether `o` holds all of this.
    pub fn within(self, o: Perms) -> bool {
        self.and(o) == self
    }

    pub fn from_keys<'a>(keys: impl IntoIterator<Item = &'a str>) -> Self {
        let mut p = Perms::default();
        for k in keys {
            match k {
                "see_everyone" => p.see_everyone = true,
                "see_network" => p.see_network = true,
                "see_downloads" => p.see_downloads = true,
                "see_server" => p.see_server = true,
                "notify" => p.notify = true,
                "manage" => p.manage = true,
                _ => {}
            }
        }
        p
    }
}

#[derive(Clone, Debug)]
pub struct AuthUser {
    pub id: String,
    pub name: String,
    /// A Jellyfin administrator. Only they can change who is allowed what.
    pub is_admin: bool,
    pub perms: Perms,
    /// What this request proved itself with: the cookie a browser carries, or a key a script sent.
    pub credential: Credential,
    /// Where the request came from, for the audit log.
    pub ip: Option<IpAddr>,
}

impl AuthUser {
    /// The key this request came through, if it did.
    pub fn key_id(&self) -> Option<i64> {
        match self.credential {
            Credential::Key { id, .. } => Some(id),
            Credential::Session => None,
        }
    }

    /// What outlives a key is done with a session, never with a key: a grant, a setting that opens FinStats, a restore
    /// (which can bring grants back), a service's connection, a key, a destination, a published profile. A leaked key
    /// revoked must take everything it could do with it. `grants::ROUTES` refuses the routes that are only ever that,
    /// in the same words; this is for what a route does sometimes, and the second lock on the others.
    pub fn session_only(&self) -> Result<(), ApiError> {
        match self.credential {
            Credential::Session => Ok(()),
            Credential::Key { .. } => Err(Turned::Session.into()),
        }
    }

    /// Whether a key may be asked about this too: what an answer holds beside what its route is for. A session holds no
    /// permissions of a key's, and is asked about nothing but its person's (`perms`).
    pub fn opens(&self, group: Group, level: Level) -> bool {
        match self.credential {
            Credential::Key { grant, .. } => grant.can.has(group, level),
            Credential::Session => true,
        }
    }

    /// An administrator, through something that reaches everybody. With a key for one's own data alone an administrator is
    /// still one (what Jellyfin opens to them, what they may start), but other people do not come back with it.
    pub fn admin_of_everyone(&self) -> bool {
        self.is_admin && self.perms.see_everyone
    }

    /// Whether the addresses inside the house that FinStats connects to may be told: an administrator's, and a key's only
    /// with the connections themselves.
    pub fn sees_connections(&self) -> bool {
        self.is_admin && self.opens(Group::Connections, Level::Read)
    }
}

/// How a request proved itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Credential {
    #[default]
    Session,
    /// What the key was given that its maker still holds.
    Key { id: i64, grant: KeyGrant },
}

/// What the headers presented, before anything is looked up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Presented {
    Bearer(String),
    Cookie(String),
}

/// The feed's own extractor: a key that opens the calendar alone in the query string, or one that opens it in the header,
/// and never the cookie: a subscribed calendar cannot send one, and a browser must not open a feed by accident.
pub struct CalendarKey(pub AuthUser);

/// May change settings, run tasks, import and delete plays.
pub struct Manager(#[allow(dead_code)] pub AuthUser);
/// May work on everybody's history: locate a title the library lost, import a tracker's history (which writes other
/// people's plays) or see the Tautulli board (which lists every Jellyfin user). Managing FinStats, and seeing everyone
/// on top of it: somebody else's viewing is never `manage`'s alone.
pub struct Historian(pub AuthUser);
/// May see the server page and the server log.
pub struct ServerViewer(#[allow(dead_code)] pub AuthUser);
/// May see what is downloading: the queue, speeds, torrent names and which client.
pub struct DownloadsViewer(#[allow(dead_code)] pub AuthUser);
/// A Jellyfin administrator: the only one who may hand out permissions. No permission stands in for it.
pub struct JellyfinAdmin(#[allow(dead_code)] pub AuthUser);

/// A non-admin's own grants, as stored. Administrators never have a row.
pub fn stored_grants(conn: &db::rusqlite::Connection, user_id: &str) -> anyhow::Result<Vec<String>> {
    let raw: Option<String> = conn.query_row("SELECT permissions FROM user_permissions WHERE user_id = ?1", [user_id], |r| r.get(0)).optional()?;
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default())
}

/// `None` = this user may not sign in at all.
pub(crate) fn effective(is_admin: bool, grants: &[String], settings: &crate::state::Settings) -> Option<Perms> {
    if is_admin {
        return Some(Perms::ALL);
    }
    if !settings.allow_user_login && !grants.iter().any(|g| g == SIGN_IN) {
        return None;
    }
    Some(Perms::from_keys(grants.iter().chain(settings.default_permissions.iter()).map(String::as_str)))
}

/// What this person holds now, read from their grants and the settings as they are: [`effective`] of the row
/// [`stored_grants`] reads, which an administrator does not have read. `None` = they may not sign in at all. Whether they
/// are disabled or gone from Jellyfin is the caller's to ask, of the users row it read `is_admin` from.
pub(crate) fn perms_now(c: &Connection, user_id: &str, is_admin: bool, settings: &crate::state::Settings) -> anyhow::Result<Option<Perms>> {
    let grants = if is_admin { vec![] } else { stored_grants(c, user_id)? };
    Ok(effective(is_admin, &grants, settings))
}

pub(crate) fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// What a session token begins with: begun on https, or on plain http. Tokens from before have neither (they are hex).
const BEGUN_ON_HTTPS: &str = "h";
const BEGUN_ON_HTTP: &str = "p";

/// Every value a cookie of this name was sent with.
pub(crate) fn cookies_named(headers: &HeaderMap, name: &str) -> Vec<String> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| {
            let (k, v) = kv.trim().split_once('=')?;
            (k == name && !v.is_empty()).then(|| v.to_string())
        })
        .collect()
}

/// The session a browser presents: the `__Host-` cookie when there is one; else the plain one, unless there are two of
/// those, which only another host's cookie for the whole domain beside ours could make, and then neither. A session
/// begun on https is never taken under the plain name, which any host of the domain may set: before the browser held
/// a `__Host-` cookie, or once it had signed out, a sibling's tossed cookie was the only one sent, and won.
///
/// Where FinStats knows it is reached by https (`https`, [`reached_by_https`]), only the `__Host-` cookie is taken: the
/// mark of where a session began was chosen by the sign-in that made it, so a sibling could toss in a plain `p…` one.
pub(crate) fn cookie_token(headers: &HeaderMap, https: bool) -> Option<String> {
    if let Some(own) = cookies_named(headers, HOST_COOKIE_NAME).into_iter().next() {
        return Some(own);
    }
    if https {
        return None;
    }
    let plain = cookies_named(headers, COOKIE_NAME);
    (plain.len() == 1).then(|| plain.into_iter().next()).flatten().filter(|t| !t.starts_with(BEGUN_ON_HTTPS))
}

/// `Authorization: Bearer <key>`: `None` when there is no such header at all (the cookie may be there),
/// `Some(Err)` when there is one that is not a bearer token, which is never quietly ignored.
pub fn bearer_token(headers: &HeaderMap) -> Option<Result<String, ApiError>> {
    let raw = headers.get(AUTHORIZATION)?.to_str().ok().map(str::trim).unwrap_or_default();
    let bad = || ApiError::new(StatusCode::UNAUTHORIZED, crate::i18n::t("server.auth.bearer_form", &[]));
    let Some((scheme, rest)) = raw.split_once(char::is_whitespace) else { return Some(Err(bad())) };
    let token = rest.trim();
    Some(if scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() { Ok(token.to_string()) } else { Err(bad()) })
}

/// The header wins over the cookie: it is an explicit act of this request where a cookie is ambient,
/// so a script sending a revoked key gets its 401 rather than quietly succeeding on a browser's session.
/// Another scheme (`Basic`, which a proxy's own sign-in passes along) beside a cookie is not FinStats' and is left alone;
/// keys are `Bearer` only.
pub fn pick_credential(headers: &HeaderMap, https: bool) -> Result<Presented, ApiError> {
    let not_bearer = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_whitespace().next())
        .is_some_and(|scheme| !scheme.eq_ignore_ascii_case("bearer"));
    if not_bearer && let Some(cookie) = cookie_token(headers, https) {
        return Ok(Presented::Cookie(cookie));
    }
    match bearer_token(headers) {
        Some(t) => Ok(Presented::Bearer(t?)),
        None => cookie_token(headers, https).map(Presented::Cookie).ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, crate::i18n::t("server.auth.sign_in_to_continue", &[]))),
    }
}

pub fn looks_like_key(s: &str) -> bool {
    s.len() == KEY_LEN && s.starts_with(KEY_PREFIX) && s[KEY_PREFIX.len()..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether a key's last use is worth writing down again.
pub fn touch_due(last_used_at: Option<i64>, now: i64) -> bool {
    last_used_at.is_none_or(|t| now - t >= KEY_TOUCH_S)
}

/// A key's secret and what the database keeps of it: the one time the first is ever seen.
pub fn new_secret() -> (String, String) {
    let mut raw = [0u8; 32];
    rand::rng().fill_bytes(&mut raw);
    let token = format!("{KEY_PREFIX}{}", hex::encode(raw));
    let hash = hash_token(&token);
    (token, hash)
}

/// A session token to its user **as they are now**, exactly like a key: a session lives thirty days, and
/// one minted for an administrator whom Jellyfin has since demoted, disabled or deleted must not go on
/// acting for who they were. Only before the users read has written their row at all (the wizard signs
/// its administrator in first) is the session what Jellyfin said at sign-in.
///
/// `home` is whether the request is from the home network (`None`: it cannot be judged); somebody Jellyfin keeps there is
/// refused from anywhere else, on every request, as Jellyfin refuses them.
pub(crate) fn resolve_session_in(c: &Connection, settings: &crate::state::Settings, token: &str, now: i64, home: Option<bool>) -> anyhow::Result<Option<AuthUser>> {
    let row = c
        .query_row(
            "SELECT s.user_id, s.user_name, COALESCE(u.is_admin, s.is_admin), COALESCE(u.is_disabled, 0), COALESCE(u.removed, 0), COALESCE(u.remote_access, 1)
             FROM sessions s LEFT JOIN users u ON u.id = s.user_id WHERE s.token_hash = ?1 AND s.expires_at > ?2",
            params![hash_token(token), now],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)? != 0, r.get::<_, i64>(3)? != 0, r.get::<_, i64>(4)? != 0, r.get::<_, i64>(5)? != 0)),
        )
        .optional()?;
    let Some((id, name, is_admin, disabled, removed, remote_access)) = row else { return Ok(None) };
    if disabled || removed || kept_home(remote_access, home) {
        return Ok(None);
    }
    let mut user = AuthUser { id, name, is_admin, perms: Perms::default(), credential: Credential::Session, ip: None };
    let Some(perms) = perms_now(c, &user.id, user.is_admin, settings)? else { return Ok(None) };
    user.perms = perms;
    Ok(Some(user))
}

/// What a request knocks on: its route in [`grants::ROUTES`], or `None` where the table has none, which no key opens.
pub(crate) type Door = Option<&'static Route>;

/// The door a request stands at, by the router's own path for it (`/api/activity/{id}`).
fn door(parts: &Parts) -> Door {
    parts.extensions.get::<MatchedPath>().and_then(|p| grants::route(parts.method.as_str(), p.as_str()))
}

/// Where a request with a key came from.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Whence {
    /// As it is written down.
    pub ip: Option<IpAddr>,
    /// As a rule may judge it ([`judged_ip`]).
    pub judged: Option<IpAddr>,
    /// Whether that is the home network.
    pub home: Option<bool>,
    /// The key stood in the address itself.
    pub in_address: bool,
}

/// Why a key opened nothing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Turned {
    /// No such key, or none that still works: unknown, revoked, run out, not begun, its maker no longer let in.
    Unknown,
    /// Not from this address.
    Address,
    /// Not in an address: only a key that opens the calendar alone may stand there.
    InAddress,
    /// It was not given this.
    Lacks(Group, Level),
    /// Nothing a key may do.
    Session,
}

impl From<Turned> for ApiError {
    fn from(t: Turned) -> ApiError {
        let (status, key) = match t {
            Turned::Unknown => (StatusCode::UNAUTHORIZED, "server.auth.sign_in_to_continue"),
            Turned::Address => (StatusCode::FORBIDDEN, "server.auth.key_address"),
            Turned::InAddress => (StatusCode::FORBIDDEN, "server.auth.feed_key_in_address"),
            Turned::Session => (StatusCode::FORBIDDEN, "server.keys.session_needed"),
            Turned::Lacks(group, level) => {
                let needed = format!("{} ({})", grants::said(group, level), grants::name(group, level));
                return ApiError::new(StatusCode::FORBIDDEN, crate::i18n::t("server.auth.key_lacks", &[("permission", needed.into())]));
            }
        };
        ApiError::new(status, crate::i18n::t(key, &[]))
    }
}

/// A key to what a request with it is, or why it is nothing: the one place a key is judged.
///
/// Its maker is read **as they are now**: a key may live years, so a demoted administrator's key demotes and a removed or
/// disabled user's dies, and the same grants and settings as a session's are read, so a permission taken away, or sign-in
/// switched off, reaches the key on the next request. What comes out is what the key was given and its maker still holds,
/// for the door it knocked on ([`KeyGrant::narrow`]), and never its maker whole.
pub(crate) fn resolve_key_in(c: &Connection, settings: &crate::state::Settings, token: &str, now: i64, from: &Whence, door: Door) -> anyhow::Result<Result<AuthUser, Turned>> {
    if !looks_like_key(token) {
        return Ok(Err(Turned::Unknown));
    }
    struct Row {
        id: i64,
        key_name: String,
        user_id: String,
        given: KeyGrant,
        filter: Option<Filter>,
        live: bool,
        last_used_at: Option<i64>,
        name: String,
        is_admin: bool,
        shut_out: bool,
        remote_access: bool,
    }
    let row = c
        .query_row(
            // `RUN_OUT` names the key's own column: `users` has none called that.
            &format!(
                "SELECT k.id, k.name, k.user_id, k.permissions, k.everyone, k.ip_allow, k.ip_deny,
                        k.revoked_at IS NULL AND (k.starts_at IS NULL OR k.starts_at <= ?2) AND NOT {},
                        k.last_used_at, u.name, u.is_admin, u.is_disabled OR u.removed, u.remote_access
                 FROM api_keys k JOIN users u ON u.id = k.user_id WHERE k.token_hash = ?1",
                crate::keys::RUN_OUT
            ),
            params![hash_token(token), now],
            |r| {
                let filter = stored_ranges(&r.get::<_, String>(5)?).zip(stored_ranges(&r.get::<_, String>(6)?)).map(|(allow, deny)| Filter { allow, deny });
                Ok(Row {
                    id: r.get(0)?, key_name: r.get(1)?, user_id: r.get(2)?, filter, live: r.get(7)?, last_used_at: r.get(8)?,
                    given: KeyGrant { can: grants::Grants::stored(&r.get::<_, String>(3)?), everyone: r.get(4)? },
                    name: r.get(9)?, is_admin: r.get(10)?, shut_out: r.get(11)?, remote_access: r.get(12)?,
                })
            },
        )
        .optional()?;
    let Some(k) = row.filter(|k| k.live && !k.shut_out && !kept_home(k.remote_access, from.home)) else { return Ok(Err(Turned::Unknown)) };
    let Some(maker) = perms_now(c, &k.user_id, k.is_admin, settings)? else { return Ok(Err(Turned::Unknown)) };
    let actor = Actor { user_id: Some(k.user_id.clone()), user_name: Some(k.name.clone()), ip: from.ip, key_id: Some(k.id) };
    // Before anything is said of what the key may do, and no use of it: a filter that cannot be read lets nobody through.
    if !k.filter.is_some_and(|f| f.admits(from.judged)) {
        note_refused(c, k.id, &k.key_name, actor, now)?;
        return Ok(Err(Turned::Address));
    }
    // An address is kept by whatever syncs the calendar and by every log on the way.
    if from.in_address && !k.given.can.is_calendar_alone() {
        return Ok(Err(Turned::InAddress));
    }
    touch_key(c, k.id, k.last_used_at, actor, now)?;
    let here = match door.map_or(Err(grants::Refused::Session), |r| k.given.admit(r.takes)) {
        Ok(here) => here,
        Err(grants::Refused::Session) => return Ok(Err(Turned::Session)),
        Err(grants::Refused::Lacks(group, level)) => return Ok(Err(Turned::Lacks(group, level))),
    };
    let perms = k.given.narrow(maker, here);
    Ok(Ok(AuthUser { id: k.user_id, name: k.name, is_admin: k.is_admin, perms, credential: Credential::Key { id: k.id, grant: k.given.held_by(k.is_admin, maker) }, ip: from.ip }))
}

/// A key's list of addresses as the database keeps it, or `None` when something in it is none.
pub(crate) fn stored_ranges(raw: &str) -> Option<Vec<Range>> {
    serde_json::from_str::<Vec<String>>(raw).ok()?.iter().map(|s| Range::parse(s).ok()).collect()
}

/// A key turned away by its address, written down once an hour: the maker hears that somebody elsewhere holds it, and a
/// script that goes on trying fills nothing.
fn note_refused(c: &Connection, id: i64, name: &str, actor: Actor, now: i64) -> anyhow::Result<()> {
    let said = |c: &Connection| c.query_row("SELECT EXISTS(SELECT 1 FROM audit WHERE at > ?1 AND kind = 'key_refused' AND key_id = ?2)", params![now - REFUSED_EVERY_S, id], |r| r.get::<_, bool>(0));
    if said(c)? {
        return Ok(());
    }
    // Looked at again under the write lock: a burst of requests is one entry.
    let tx = crate::db::rusqlite::Transaction::new_unchecked(c, crate::db::rusqlite::TransactionBehavior::Immediate)?;
    if !said(&tx)? {
        audit::record_quietly(&tx, &audit::Entry::new("key_refused", actor).at(now).target(id.to_string()).detail(json!({ "name": name })).outcome("refused"));
    }
    Ok(tx.commit()?)
}

/// The address a request came from, when the listener recorded one, and the one Jellyfin's rule on remote access is
/// judged by ([`judged_ip`]).
fn request_ip(parts: &Parts, app: &App) -> (Option<IpAddr>, Option<IpAddr>) {
    match parts.extensions.get::<ConnectInfo<SocketAddr>>() {
        Some(ConnectInfo(peer)) => (Some(client_ip(app, &parts.headers, *peer)), judged_ip(app, &parts.headers, *peer)),
        None => (None, None),
    }
}

/// What a reverse proxy adds to a request it passes on, and a browser at home never sends.
const PROXY_SIGNS: [&str; 6] = ["x-forwarded-for", "x-forwarded-proto", "x-forwarded-host", "x-real-ip", "forwarded", "via"];

/// The address whether somebody is at home is judged by: the client's, unless the request came through a proxy that
/// FinStats does not believe, or that does not say whose it is. Then every request is that proxy's own private address,
/// home for everybody, and the rule must have nothing to judge by rather than let everybody in.
pub(crate) fn judged_ip(app: &App, headers: &HeaderMap, peer: SocketAddr) -> Option<IpAddr> {
    if !PROXY_SIGNS.iter().any(|h| headers.contains_key(*h)) {
        return Some(client_ip(app, headers, peer));
    }
    (app.trust_proxy.trusts(canonical(peer.ip())) && names_a_client(headers)).then(|| client_ip(app, headers, peer))
}

/// Whether `X-Forwarded-For` ends in an address, as the proxy in front writes it.
fn names_a_client(headers: &HeaderMap) -> bool {
    headers.get_all("x-forwarded-for").iter().next_back().and_then(|v| v.to_str().ok()).and_then(|l| l.rsplit(',').next()).and_then(forwarded_entry).is_some()
}

/// The same resolution for a connection that outlives its request (the live channel), which keeps what it presented
/// and asks again: a session signed out or a key revoked must close it as it would refuse a request.
pub(crate) async fn resolve_presented(presented: Presented, (ip, judged): (Option<IpAddr>, Option<IpAddr>), door: Door, app: &App) -> Result<AuthUser, ApiError> {
    resolve(presented, Whence { ip, judged, ..Default::default() }, door, app).await
}

/// A presented credential to its user: the one place a request proves who it is, and, with a key, what it may do at this
/// door.
async fn resolve(presented: Presented, from: Whence, door: Door, app: &App) -> Result<AuthUser, ApiError> {
    let settings = app.settings();
    let user = app
        .db
        .call(move |c| {
            let now = db::now();
            let home = from.judged.map(|ip| crate::network::home_for_who_is_kept_home(c, ip)).transpose()?;
            match presented {
                Presented::Cookie(token) => Ok(resolve_session_in(c, &settings, &token, now, home)?.ok_or(Turned::Unknown)),
                Presented::Bearer(token) => resolve_key_in(c, &settings, &token, now, &Whence { home, ..from }, door),
            }
        })
        .await??;
    Ok(AuthUser { ip: from.ip, ..user })
}

/// Write a key's last use down, once a minute at most; its first use is an audit entry. `last` is the last use as this
/// request read it, and only the request that finds it still so writes: of a burst that all read the same, one does, so a
/// new key's first use is one entry however many requests it began with.
fn touch_key(c: &Connection, id: i64, last: Option<i64>, actor: Actor, now: i64) -> anyhow::Result<()> {
    if !touch_due(last, now) {
        return Ok(());
    }
    let wrote = c.execute("UPDATE api_keys SET last_used_at = ?2, last_used_ip = ?3 WHERE id = ?1 AND last_used_at IS ?4", params![id, now, actor.ip.map(|i| i.to_string()), last])?;
    if wrote == 1 && last.is_none() {
        audit::record_quietly(c, &audit::Entry::new("key_used", actor).at(now).target(id.to_string()));
    }
    Ok(())
}

/// Which peers' `X-Forwarded-For` (and `X-Forwarded-Host`, `X-Forwarded-Proto`) is believed: `FINSTATS_TRUST_PROXY`.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Proxies {
    /// Nobody's (unset, `0`, `false`): every request is the address it came from.
    #[default]
    Off,
    /// `1` or `true`, as it always was: a peer on this machine or a private network is a proxy, and only the last entry,
    /// the one it wrote, is believed. A peer from outside is itself, so a port reachable beside the proxy picks nothing.
    Local,
    /// A list of addresses and ranges (`172.18.0.0/16, 10.0.0.2`): those peers are proxies, and the header is walked
    /// from the right past every hop that is one of them.
    Named(Vec<Range>),
}

impl Proxies {
    pub fn parse(raw: &str) -> anyhow::Result<Proxies> {
        let raw = raw.trim();
        if raw.is_empty() || raw == "0" || raw.eq_ignore_ascii_case("false") {
            return Ok(Proxies::Off);
        }
        if raw == "1" || raw.eq_ignore_ascii_case("true") {
            return Ok(Proxies::Local);
        }
        let mut nets = vec![];
        for entry in raw.split([',', ' ']).map(str::trim).filter(|e| !e.is_empty()) {
            nets.push(Range::parse(entry).map_err(|e| match e {
                Bad::Address => anyhow::anyhow!("FINSTATS_TRUST_PROXY: `{entry}` is not an address or a range of addresses"),
                Bad::Prefix => anyhow::anyhow!("FINSTATS_TRUST_PROXY: `{entry}` has no valid prefix length"),
            })?);
        }
        Ok(Proxies::Named(nets))
    }

    /// Whether this peer is a proxy whose forwarded headers are believed.
    pub fn trusts(&self, peer: IpAddr) -> bool {
        let peer = canonical(peer);
        match self {
            Proxies::Off => false,
            Proxies::Local => db::is_local_ip(&peer.to_string()).unwrap_or(false),
            Proxies::Named(nets) => nets.iter().any(|net| net.holds(peer)),
        }
    }

    /// What the start-up log says about it.
    pub fn describe(&self) -> Option<String> {
        match self {
            Proxies::Off => None,
            Proxies::Local => Some("FINSTATS_TRUST_PROXY=1: X-Forwarded-For is believed only from a peer on this machine or a private network, one hop; name the proxy's address (or range) instead to be exact".into()),
            Proxies::Named(nets) => Some(format!(
                "X-Forwarded-For is believed from {}",
                nets.iter().map(Range::to_string).collect::<Vec<_>>().join(", ")
            )),
        }
    }
}

/// One `X-Forwarded-For` entry: an address, with or without a port (`203.0.113.9:51234`, `[2001:db8::7]:443`).
fn forwarded_entry(raw: &str) -> Option<IpAddr> {
    let raw = raw.trim().trim_matches('"');
    if let Ok(ip) = raw.parse::<IpAddr>() {
        return Some(canonical(ip));
    }
    raw.parse::<SocketAddr>().ok().map(|s| canonical(s.ip()))
}

/// The address a request came from. Without a believed proxy, the peer. Behind one, `X-Forwarded-For` read from the
/// right: every entry before the proxy's own came from the client, which may put anything there, a header line of its own
/// included (some proxies add a line rather than extend the client's, so the last line is the proxy's).
pub fn client_ip(app: &App, headers: &HeaderMap, peer: SocketAddr) -> IpAddr {
    let peer_ip = canonical(peer.ip());
    let proxies = &app.trust_proxy;
    if !proxies.trusts(peer_ip) {
        warn_unbelieved(proxies, headers, peer_ip);
        return peer_ip;
    }
    warn_unnamed(headers, peer_ip);
    let lines: Vec<&str> = headers.get_all("x-forwarded-for").iter().filter_map(|v| v.to_str().ok()).collect();
    let mut entries = lines.iter().flat_map(|l| l.split(',')).collect::<Vec<_>>().into_iter().rev();
    if *proxies == Proxies::Local {
        return entries.next().and_then(forwarded_entry).unwrap_or(peer_ip);
    }
    let mut hop = peer_ip;
    for entry in entries {
        let Some(ip) = forwarded_entry(entry) else { return hop };
        hop = ip;
        if !proxies.trusts(hop) {
            break;
        }
    }
    hop
}

/// Once per run: with no proxy believed, a peer on this network sent `X-Forwarded-For`, which is a reverse proxy in front
/// of FinStats, and every request through it then counts as the proxy's (one sign-in limit for the whole internet).
fn warn_unbelieved(proxies: &Proxies, headers: &HeaderMap, peer: IpAddr) {
    static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if *proxies == Proxies::Off
        && headers.contains_key("x-forwarded-for")
        && db::is_local_ip(&peer.to_string()).unwrap_or(false)
        && !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        tracing::warn!(
            "a request from {peer} carried X-Forwarded-For, but FINSTATS_TRUST_PROXY is not set: every request through that proxy counts as the proxy's own address, sign-in limit included. Set FINSTATS_TRUST_PROXY to the proxy's address"
        );
    }
}

/// Once per run: a believed proxy passes requests on without saying whose they are (nginx adds no `X-Forwarded-For` by
/// itself), so everybody shares its address and its one sign-in limit, and nobody kept to the home network gets in.
fn warn_unnamed(headers: &HeaderMap, peer: IpAddr) {
    static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if PROXY_SIGNS.iter().any(|h| headers.contains_key(*h)) && !names_a_client(headers) && !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::warn!(
            "the proxy at {peer} passes requests on without X-Forwarded-For: everybody behind it counts as one address, sign-in limit included, and people Jellyfin keeps to the home network cannot sign in through it. Have it send X-Forwarded-For"
        );
    }
}

impl FromRequestParts<App> for AuthUser {
    type Rejection = ApiError;

    /// Every route but the calendar feed: the cookie, or a key that was given the route. Grants are read on every
    /// request, so a change by an administrator applies at once, to a key as much as to a session.
    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Self::Rejection> {
        let (ip, judged) = request_ip(parts, app);
        resolve(pick_credential(&parts.headers, reached_by_https(app, &parts.headers))?, Whence { ip, judged, ..Default::default() }, door(parts), app).await
    }
}

impl FromRequestParts<App> for CalendarKey {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Self::Rejection> {
        let in_query = parts.uri.query().and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("key=")).map(|v| v.trim().to_string())).filter(|v| !v.is_empty());
        let in_address = in_query.is_some();
        let presented = match in_query {
            Some(token) => Presented::Bearer(token),
            None => match bearer_token(&parts.headers) {
                Some(t) => Presented::Bearer(t?),
                None => return Err(ApiError::new(StatusCode::UNAUTHORIZED, crate::i18n::t("server.auth.feed_needs_key", &[]))),
            },
        };
        let (ip, judged) = request_ip(parts, app);
        let user = resolve(presented, Whence { ip, judged, home: None, in_address }, door(parts), app).await?;
        Ok(CalendarKey(user))
    }
}

/// A gate over [`AuthUser`]: whoever the request is from, and then the one thing `$may` asks of them, turned away with
/// `$refusal` otherwise. A gate that asks two things asks them in the order written, and refuses with the first one
/// missing. One body for all of them, so how a gate resolves a request cannot differ from one to the next.
macro_rules! gated {
    ($name:ident $(, $may:expr, $refusal:expr)+) => {
        impl FromRequestParts<App> for $name {
            type Rejection = ApiError;

            async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Self::Rejection> {
                let user = AuthUser::from_request_parts(parts, app).await?;
                $(
                    let may: fn(&AuthUser) -> bool = $may;
                    if !may(&user) {
                        return Err($refusal);
                    }
                )+
                Ok($name(user))
            }
        }
    };
}

gated!(Manager, |user| user.perms.manage, ApiError::not_permitted("manage FinStats"));
gated!(Historian, |user| user.perms.manage, ApiError::not_permitted("manage FinStats"), |user| user.perms.see_everyone, ApiError::not_permitted("see other people's statistics"));
gated!(ServerViewer, |user| user.perms.see_server, ApiError::not_permitted("see the server"));
gated!(DownloadsViewer, |user| user.perms.see_downloads, ApiError::not_permitted("see what is downloading"));
gated!(JellyfinAdmin, |user| user.is_admin, ApiError::forbidden());

fn session_cookie(token: &str, max_age: i64, secure: bool) -> HeaderValue {
    let name = if secure { HOST_COOKIE_NAME } else { COOKIE_NAME };
    let mut c = format!("{name}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}");
    if secure {
        c.push_str("; Secure");
    }
    HeaderValue::from_str(&c).expect("cookie is ascii")
}

/// The session's cookie set, and on https the plain one from before the `__Host-` name cleared beside it.
fn set_session(resp: &mut Response, token: &str, max_age: i64, secure: bool) {
    resp.headers_mut().append(SET_COOKIE, session_cookie(token, max_age, secure));
    if secure {
        resp.headers_mut().append(SET_COOKIE, session_cookie("", 0, false));
    }
}

/// Whether a session begun by this request is an https one (a Secure `__Host-` cookie, a token marked `h`): the page that
/// signs in is on https, which its proxy says, or the browser does in the `Origin` every sign-in (a POST) carries, or the
/// request was asked for at FinStats' public address and that is https. A proxy's word and the browser's can only ever
/// make a cookie stricter, so neither needs a trusted proxy.
pub(crate) fn is_https(app: &App, headers: &HeaderMap) -> bool {
    let origin = headers.get("origin").and_then(|v| v.to_str().ok()).map(str::to_ascii_lowercase);
    proxy_says_https(headers) || origin.is_some_and(|v| v.starts_with("https://")) || at_public_https(app, headers)
}

/// Whether `X-Forwarded-Proto` says https, as the first proxy (the one the browser reached) wrote it. The same reading
/// for where a session begins and for which cookie name is taken, or a session begun as a plain one was refused.
fn proxy_says_https(headers: &HeaderMap) -> bool {
    headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()).and_then(|v| v.split(',').next()).is_some_and(|v| means_https(v.trim()))
}

/// Whether a scheme in `X-Forwarded-Proto` is https's: `wss` is the same for a WebSocket, and Traefik writes that on an
/// upgrade.
pub(crate) fn means_https(scheme: &str) -> bool {
    scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("wss")
}

/// Whether the request was asked for at FinStats' public address (its `Host`) and that address is https. Only then: the
/// same install reached over plain http at an address in the house can hold no `__Host-` cookie, and refusing the plain
/// one there locked everybody out.
fn at_public_https(app: &App, headers: &HeaderMap) -> bool {
    let public = app.settings().public_url.trim().to_ascii_lowercase();
    let Some(rest) = public.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let asked = headers.get(HOST).and_then(|v| v.to_str().ok()).map(|h| h.trim().to_ascii_lowercase());
    !host.is_empty() && asked.is_some_and(|a| a == host || a.strip_suffix(":443") == Some(host))
}

/// Whether FinStats knows this request reached it by https: a proxy says so, or it was asked for at the public address
/// and that is https. Then the plain cookie name, which any host of the domain may set, is never taken ([`cookie_token`]).
/// A proxy's word needs no trust, whichever peer sends it, so who sent it is not asked: it can only ever make the rule
/// stricter, as for [`is_https`], and a proxy not named in FINSTATS_TRUST_PROXY that passed on a `Host` of its own let
/// the plain name be taken on an https page. A browser on plain http in the house sends no such header.
pub(crate) fn reached_by_https(app: &App, headers: &HeaderMap) -> bool {
    proxy_says_https(headers) || at_public_https(app, headers)
}

/// `connections`: whether the address FinStats reads Jellyfin at may be told ([`AuthUser::sees_connections`]).
async fn user_json(app: &App, id: &str, name: &str, is_admin: bool, connections: bool, perms: Perms) -> Value {
    let uid = id.to_string();
    // `welcomed`: whether they have been through the welcome, on any browser.
    // `first_day`: the day their history begins on, so a page can offer the days there are.
    let everyone = perms.see_everyone;
    let (has_image, welcomed, first_day) = app
        .db
        .call(move |c| {
            let image = c.query_row("SELECT image_tag IS NOT NULL FROM users WHERE id = ?1", [&uid], |r| r.get::<_, bool>(0)).optional()?.unwrap_or(false);
            Ok((image, crate::welcome::welcomed(c, &uid)?, crate::stats::first_day(c, (!everyone).then_some(&*uid))?))
        })
        .await
        .unwrap_or_default();
    // `features`: which optional pages have something behind them (a connected Sonarr, a Seerr, …). `jellyfin_details`:
    // a title's page in Jellyfin is this followed by its id, for a link offered where the answer had none to give (a menu).
    // The address an administrator gave for people to open Jellyfin at; the one FinStats reads it at, often inside the
    // house, only to administrators (`stats::jellyfin_base`, as a title's own link).
    let jellyfin_details = crate::stats::jellyfin_base(app, connections).map(|b| crate::jellyfin::web_link(&b, ""));
    // `public_url`: the address FinStats is reached at, for a link made in the page (a calendar feed's); the settings
    // that hold it are a manager's to read.
    let public_url = Some(app.settings().public_url.trim_end_matches('/').to_string()).filter(|u| !u.is_empty());
    // `now_playing`: how many streams the dashboard will show them, so it opens at the size it will have.
    json!({ "id": id, "name": name, "is_admin": is_admin, "has_image": has_image, "welcomed": welcomed, "permissions": perms, "features": crate::services::features(app),
            "now_playing": crate::stats::streams_of(app, id, perms.see_everyone), "first_day": first_day, "jellyfin_details": jellyfin_details, "public_url": public_url })
}

/// What Jellyfin has just said about somebody it let in, written to their users row: a session reads that
/// row live, so it must never be older than the sign-in it serves. Without this, a row the users read has
/// not reached yet (written by a Jellystat import from the file's own word for who administers Jellyfin)
/// would make a session an administrator's that Jellyfin never did.
/// Answers whether the row changed (or was new), which is when that person's open connections must look again.
///
/// `asked` is when Jellyfin was asked: a users read written since then is the newer word, and is left as it is. Somebody
/// disabled while their sign-in was under way was put back by it, with every session and key they had.
pub(crate) fn remember_sign_in(c: &Connection, user_id: &str, user_name: &str, is_admin: bool, policy: &crate::access::Policy, remote_access: bool, asked: i64) -> anyhow::Result<bool> {
    if c.query_row("SELECT EXISTS(SELECT 1 FROM users WHERE id = ?1 AND updated_at >= ?2)", params![user_id, asked], |r| r.get(0))? {
        return Ok(false);
    }
    let changed = c.execute(
        "INSERT INTO users(id, name, is_admin, is_disabled, removed, updated_at, remote_access) VALUES (?1, ?2, ?3, 0, 0, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, is_admin = excluded.is_admin, is_disabled = 0, removed = 0, remote_access = excluded.remote_access
         WHERE users.name IS NOT excluded.name OR users.is_admin IS NOT excluded.is_admin OR users.is_disabled <> 0 OR users.removed <> 0
            OR users.remote_access IS NOT excluded.remote_access",
        params![user_id, user_name, is_admin, asked, remote_access],
    )?;
    // What of the library Jellyfin lets them see, from the same answer: a change there is a change for their connections too.
    let access = crate::access::store(c, user_id, policy)?;
    Ok(changed > 0 || access)
}

/// The most sign-ins one person keeps open at once: every device they use, many times over. A session is a row kept
/// for thirty days, and somebody with a password could otherwise sign in in a loop and fill the table and the disk.
pub(crate) const SESSIONS_PER_USER: usize = 30;

/// A new session, written, and that person's oldest beyond [`SESSIONS_PER_USER`] let go, never the new one. Answers how
/// many were let go.
#[allow(clippy::too_many_arguments)]
pub(crate) fn store_session(c: &Connection, hash: &str, user_id: &str, user_name: &str, is_admin: bool, now: i64, ip: Option<&str>, ua: Option<&str>) -> anyhow::Result<usize> {
    c.execute(
        "INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at, ip, user_agent, seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, (SELECT COALESCE(MAX(seq), 0) + 1 FROM sessions WHERE user_id = ?2))",
        params![hash, user_id, user_name, is_admin, now, now + SESSION_TTL_S, ip, ua],
    )?;
    Ok(c.execute(
        "DELETE FROM sessions WHERE user_id = ?1 AND token_hash <> ?2 AND token_hash NOT IN (
           SELECT token_hash FROM sessions WHERE user_id = ?1 AND token_hash <> ?2 ORDER BY created_at DESC, seq DESC LIMIT ?3)",
        params![user_id, hash, SESSIONS_PER_USER as i64 - 1],
    )?)
}

/// A session for `who`, as Jellyfin has just described them (its sign-in answer, whose own session is ended already):
/// their users row brought up to that answer, the session written, and the cookie set on the answer the page is given.
/// `perms` is what they hold here, `asked` a moment Jellyfin's word is no older than ([`remember_sign_in`]).
async fn start_session(app: &App, headers: &HeaderMap, ip: IpAddr, who: jellyfin::AuthResult, perms: Perms, asked: i64) -> ApiResult<Response> {
    let jellyfin::AuthResult { user_id, user_name, is_admin, policy, remote_access, .. } = who;
    let mut raw = [0u8; 32];
    rand::rng().fill_bytes(&mut raw);
    let secure = is_https(app, headers);
    let token = format!("{}{}", if secure { BEGUN_ON_HTTPS } else { BEGUN_ON_HTTP }, hex::encode(raw));
    let hash = hash_token(&token);
    let ua =headers.get("user-agent").and_then(|v| v.to_str().ok()).map(|s| s.chars().take(200).collect::<String>());
    let (uid, uname, ip_s) = (user_id.clone(), user_name.clone(), ip.to_string());
    let changed = app
        .db
        .call(move |c| {
            let now = db::now();
            c.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])?;
            let row = remember_sign_in(c, &uid, &uname, is_admin, &policy, remote_access, asked)?;
            let let_go = store_session(c, &hash, &uid, &uname, is_admin, now, Some(&ip_s), ua.as_deref())?;
            Ok(row || let_go > 0)
        })
        .await?;
    // What Jellyfin just said about this person may have changed their row, and their oldest session may have given way to
    // this one: then their own connections look again, and nobody else's. A sign-in that changed nothing asks nothing.
    if changed {
        app.live_feed.recheck_person(&user_id);
    }
    let body = Json(json!({ "user": user_json(app, &user_id, &user_name, is_admin, is_admin, perms).await }));
    let mut resp = body.into_response();
    set_session(&mut resp, &token, SESSION_TTL_S, secure);
    Ok(resp)
}

/// The most addresses (and /48s) the limiter remembers at once. Past it a new one is refused until a window ends, never
/// an old one forgotten: forgetting the oldest let a guesser with more addresses than this take them in turn, each
/// forgotten before its tenth try.
const ATTEMPTS_REMEMBERED: usize = 10_000;
/// Tries per IPv6 /48 in a window, across all its /64s: a network is often given a whole /48, 65,536 /64s.
const WIDE_ATTEMPTS: u32 = 5 * MAX_ATTEMPTS;
/// Failed sign-ins a minute on the whole server past which nobody's attempt is forwarded until the minute has passed. A
/// household mistypes a few; this many is somebody guessing from more addresses than any limit per address can see. Only
/// attempts put to Jellyfin count, those still waiting on it included (`forward`).
const FAILURES_PER_MINUTE: usize = 60;

/// One address's (or one /48's) attempts in its window.
#[derive(Clone, Copy)]
struct Bucket {
    tries: u32,
    since: i64,
    /// Whether this window's first failure has been written to the audit log; the rest are not.
    audited: bool,
}

/// What the sign-in limiter remembers.
#[derive(Default)]
pub struct Attempts {
    buckets: HashMap<IpAddr, Bucket>,
    /// The same, per IPv6 /48.
    wide: HashMap<IpAddr, Bucket>,
    /// When each failure Jellyfin gave in the last minute happened, server-wide.
    failures: std::collections::VecDeque<i64>,
    /// Attempts put to Jellyfin and not answered yet: each holds a place in the minute until it is.
    forwarded: usize,
}

impl Attempts {
    /// How many addresses and /48s are remembered now.
    #[cfg(test)]
    pub fn remembered(&self) -> usize {
        self.buckets.len().max(self.wide.len())
    }

    fn forget_old(&mut self, now: i64) {
        self.buckets.retain(|_, b| now - b.since < ATTEMPT_WINDOW_S);
        self.wide.retain(|_, b| now - b.since < ATTEMPT_WINDOW_S);
        while self.failures.front().is_some_and(|t| now - t >= 60) {
            self.failures.pop_front();
        }
    }

    /// One try of this address's and its /48's window taken, or the refusal when either is spent.
    pub(crate) fn take(&mut self, ip: IpAddr, now: i64) -> Result<(), ApiError> {
        self.forget_old(now);
        let key = attempt_bucket(ip);
        room(&self.buckets, key, MAX_ATTEMPTS, now)?;
        if let Some(w) = wide_bucket(ip) {
            room(&self.wide, w, WIDE_ATTEMPTS, now)?;
            self.wide.entry(w).or_insert(Bucket { tries: 0, since: now, audited: false }).tries += 1;
        }
        self.buckets.entry(key).or_insert(Bucket { tries: 0, since: now, audited: false }).tries += 1;
        Ok(())
    }

    /// The one try [`Attempts::take`] counted, given back, and nothing more.
    pub(crate) fn give_back(&mut self, ip: IpAddr) {
        let wide = wide_bucket(ip).and_then(|w| self.wide.get_mut(&w));
        for b in self.buckets.get_mut(&attempt_bucket(ip)).into_iter().chain(wide) {
            b.tries = b.tries.saturating_sub(1);
        }
    }
}

/// Whose attempts an address counts as: an IPv4 address, or a whole IPv6 /64, which one machine holds and may
/// take any address in. An IPv4 address written inside IPv6 is that address.
pub(crate) fn attempt_bucket(ip: IpAddr) -> IpAddr {
    match canonical(ip) {
        IpAddr::V6(v6) => IpAddr::V6(std::net::Ipv6Addr::from(u128::from(v6) & !((1u128 << 64) - 1))),
        v4 => v4,
    }
}

/// The IPv6 /48 an address is in, if it is IPv6.
pub(crate) fn wide_bucket(ip: IpAddr) -> Option<IpAddr> {
    match attempt_bucket(ip) {
        IpAddr::V6(v6) => Some(IpAddr::V6(std::net::Ipv6Addr::from(u128::from(v6) & !((1u128 << 80) - 1)))),
        IpAddr::V4(_) => None,
    }
}

fn too_many(wait_s: i64) -> ApiError {
    ApiError::new(StatusCode::TOO_MANY_REQUESTS, crate::i18n::t("server.auth.too_many_attempts", &[("count", ((wait_s.max(1) + 59) / 60).into())]))
}

/// Room for one more try in `map` under `key`, at most `max` a window: refused when spent, or when the map is full and
/// `key` is new. Nothing is counted here.
fn room(map: &HashMap<IpAddr, Bucket>, key: IpAddr, max: u32, now: i64) -> Result<(), ApiError> {
    match map.get(&key) {
        Some(b) if b.tries >= max => Err(too_many(ATTEMPT_WINDOW_S - (now - b.since))),
        Some(_) => Ok(()),
        None if map.len() >= ATTEMPTS_REMEMBERED => Err(too_many(ATTEMPT_WINDOW_S)),
        None => Ok(()),
    }
}

/// What signing in keeps between one request and the next, the server's own: kept by the process, every server a test
/// made shared it, and one slow refusal there made every refusal beside it wait as long.
#[derive(Default)]
pub struct SignIns {
    attempts: std::sync::Mutex<Attempts>,
    /// How long Jellyfin takes to turn a password down.
    failure_time: std::sync::Mutex<FailureTime>,
    /// The Jellyfin addresses whose last sign-in question could not be answered, each with how long finding that out
    /// took. While one is here, a name refused without asking is told what a name put to it is told, as late: a name put
    /// to a Jellyfin that could not answer was told so at once, and one refused here was told "wrong password" later, so
    /// the answer said which names were somebody. Jellyfin's next answer to a sign-in takes its address out again.
    unanswered: std::sync::Mutex<Vec<(String, std::time::Duration)>>,
    /// Held from the last look at whether FinStats is set up to the config being written: two people finishing the
    /// wizard at once both found it not set up, and the second overwrote the first's Jellyfin.
    setup_finishing: tokio::sync::Mutex<()>,
}

/// The sign-in limiter, held. A panic while it was held is no reason to refuse every sign-in after it: what it holds is
/// counts, as good after as before.
pub(crate) fn attempts(app: &App) -> std::sync::MutexGuard<'_, Attempts> {
    app.sign_ins.attempts.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Sliding-window limiter against password guessing through FinStats: per address (an IPv6 /64) and per IPv6 /48. The whole
/// server's minute is looked at where a name is put to Jellyfin (`forward`), never here: only real names fill it, so a
/// refusal of everybody once it is full said that the names tried were real.
fn check_rate_limit(app: &App, ip: IpAddr) -> Result<(), ApiError> {
    attempts(app).take(ip, db::now())
}

/// A sign-in that worked is not a guess: it gives back its own attempt and nothing more. Clearing the address's count
/// here let anybody allowed in guess at any account without a limit, a sign-in of their own between every nine.
fn signed_in(app: &App, ip: IpAddr) {
    attempts(app).give_back(ip);
}

/// A place in the server's minute for one attempt put to Jellyfin, taken in the same step as the look at whether there is
/// one: looked at apart, every attempt that arrived before the first answers came back found room. Given back when it is
/// dropped; `refused` makes it one of the minute's failures instead.
pub(crate) struct Forwarded {
    app: App,
}

/// Room in the server's minute for one more attempt put to Jellyfin, or the refusal to give it.
fn forward(app: &App) -> Result<Forwarded, ApiError> {
    let now = db::now();
    let mut a = attempts(app);
    a.forget_old(now);
    if a.failures.len() + a.forwarded >= FAILURES_PER_MINUTE {
        return Err(too_many(60 - (now - a.failures.front().copied().unwrap_or(now))));
    }
    a.forwarded += 1;
    Ok(Forwarded { app: app.clone() })
}

impl Forwarded {
    /// Jellyfin turned it down: one of the minute's failures.
    fn refused(self) {
        attempts(&self.app).failures.push_back(db::now());
    }
}

impl Drop for Forwarded {
    fn drop(&mut self) {
        let mut a = attempts(&self.app);
        a.forwarded = a.forwarded.saturating_sub(1);
    }
}

/// A sign-in refused, here or by Jellyfin. Answers whether it is this address's first failure of its window, the one
/// written to the audit log.
fn failed(app: &App, ip: IpAddr) -> bool {
    let mut a = attempts(app);
    match a.buckets.get_mut(&attempt_bucket(ip)) {
        Some(b) if !b.audited => {
            b.audited = true;
            true
        }
        Some(_) => false,
        None => true,
    }
}

/// The settings row that says Jellyfin's users have been read once. Never lowered, and never in a backup.
const USERS_READ_KEY: &str = "users_read";

/// Mark the users as read, in the same transaction that wrote them: the moment of the first read is kept. Called by the
/// users read alone.
pub(crate) fn users_were_read(c: &Connection, now: i64) -> anyhow::Result<()> {
    c.execute("INSERT OR IGNORE INTO settings(key, value) VALUES (?1, ?2)", crate::db::rusqlite::params![USERS_READ_KEY, now.to_string()])?;
    Ok(())
}

/// Whether a sign-in as `name` may be put to Jellyfin: `Some(false)` when the name is nobody who may use FinStats (no such
/// user, disabled or gone in Jellyfin, or not let in), `None` while the users have never been read and so nobody is
/// known (a fresh install's first sign-ins, the wizard's own among them), which Jellyfin alone decides. Read once is
/// read for good ([`users_were_read`]): the last run's state was lowered by any read that failed after it.
pub(crate) fn may_try(c: &Connection, settings: &crate::state::Settings, name: &str) -> anyhow::Result<Option<bool>> {
    // A finished run from before the mark was written counts too, so an install that read its users before still knows them.
    let read: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key = ?1) OR EXISTS(SELECT 1 FROM task_runs WHERE task = 'sync_users' AND state = 'ok')",
        [USERS_READ_KEY],
        |r| r.get(0),
    )?;
    if !read {
        return Ok(None);
    }
    // Case is folded here, not by SQLite, whose NOCASE folds ASCII alone: "Åse" typing `åse`, which Jellyfin takes, was
    // told "wrong password" without Jellyfin being asked.
    let typed = name.to_lowercase();
    let mut stmt = c.prepare("SELECT id, is_admin, name FROM users WHERE is_disabled = 0 AND removed = 0")?;
    let found: Vec<(String, bool)> = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, String>(2)?)))?
        .filter_map(|r| r.map(|(id, admin, n)| (n.to_lowercase() == typed).then_some((id, admin))).transpose())
        .collect::<Result<_, _>>()?;
    for (id, is_admin) in found {
        if perms_now(c, &id, is_admin, settings)?.is_some() {
            return Ok(Some(true));
        }
    }
    Ok(Some(false))
}

/// How long Jellyfin takes to turn a password down (it hashes what it was sent) at its slower of late, so that a name
/// refused without asking it is answered no sooner: an answer quicker than Jellyfin ever gives would tell that the name is
/// nobody. Its average did that for every other try.
#[derive(Clone, Copy)]
pub(crate) struct FailureTime(std::time::Duration);

impl Default for FailureTime {
    fn default() -> Self {
        FailureTime(Self::FIRST_GUESS)
    }
}

impl FailureTime {
    /// Before Jellyfin has turned anybody down: about what a Jellyfin on modest hardware takes.
    pub const FIRST_GUESS: std::time::Duration = std::time::Duration::from_millis(400);
    /// No refusal waits longer than this, however slow one answer was.
    pub const LONGEST: std::time::Duration = std::time::Duration::from_secs(5);

    /// One more refusal Jellyfin took this long over: a slower one counts at once, a quicker one brings it down by a tenth
    /// of the difference.
    pub fn saw(&mut self, took: std::time::Duration) {
        let took = took.min(Self::LONGEST);
        self.0 = took.max((self.0 * 9 + took) / 10);
    }

    pub fn typical(&self) -> std::time::Duration {
        self.0
    }
}

/// Whether a sign-in Jellyfin accepted is refused because Jellyfin keeps that person to the home network and the address
/// is not on it (`local`: `Some(true)` at home, `None` when it cannot be judged). Jellyfin judges its switch on the address
/// that asks it, which here is FinStats' own, so FinStats applies it to the real one.
fn kept_home(remote_access: bool, local: Option<bool>) -> bool {
    !remote_access && local != Some(true)
}

/// How much more than `typical` a refusal waits: 5 to 35%, drawn for each.
const REFUSAL_JITTER: std::ops::Range<f64> = 1.05..1.35;

/// When a refusal of a request that `began` then is answered: `typical` and a little more (`jitter`) after its start,
/// whatever has been spent since.
fn refusal_deadline(began: tokio::time::Instant, typical: std::time::Duration, jitter: f64) -> tokio::time::Instant {
    began + typical.mul_f64(jitter)
}

/// Wait until `typical` and a little more (5 to 35%) has passed since `began`, and no longer if it has: every refusal, of a
/// name refused here or one Jellyfin turned down, is answered at one deadline from the start of the request, or how soon
/// it came would tell which names are somebody.
async fn refuse_no_sooner(began: tokio::time::Instant, typical: std::time::Duration) {
    let jitter = rand::RngExt::random_range(&mut rand::rng(), REFUSAL_JITTER);
    tokio::time::sleep_until(refusal_deadline(began, typical, jitter)).await;
}

/// How long Jellyfin takes to turn a password down, held; after a panic too, as the limiter is ([`attempts`]).
fn failure_time(app: &App) -> std::sync::MutexGuard<'_, FailureTime> {
    app.sign_ins.failure_time.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The Jellyfins that are not answering (`SignIns::unanswered`), held; after a panic too.
fn not_answering(app: &App) -> std::sync::MutexGuard<'_, Vec<(String, std::time::Duration)>> {
    app.sign_ins.unanswered.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// How long the last sign-in put to this Jellyfin took to fail, while it cannot answer.
fn unanswered(app: &App, base: &str) -> Option<std::time::Duration> {
    not_answering(app).iter().find(|(b, _)| b == base).map(|(_, took)| *took)
}

/// What the last sign-in put to this Jellyfin found: `Some(took)` when it could not answer, `None` when it did.
fn saw_jellyfin(app: &App, base: &str, could_not_answer: Option<std::time::Duration>) {
    let mut list = not_answering(app);
    list.retain(|(b, _)| b != base);
    if let Some(took) = could_not_answer {
        list.push((base.to_string(), took.min(FailureTime::LONGEST)));
    }
}

/// What a sign-in is told while Jellyfin cannot answer.
pub(crate) fn jellyfin_unreachable() -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, crate::i18n::t("server.auth.unreachable", &[]))
}

#[derive(Deserialize)]
pub struct LoginBody {
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
}

pub async fn login(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<LoginBody>,
) -> ApiResult<Response> {
    let jf = app
        .jellyfin()
        .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, crate::i18n::t("server.auth.not_connected", &[])))?;
    let began = tokio::time::Instant::now();
    let username = body.username.trim();
    if username.is_empty() {
        return Err(ApiError::bad_request(crate::i18n::t("server.auth.enter_username", &[])));
    }
    let ip = client_ip(&app, &headers, peer);
    check_rate_limit(&app, ip)?;
    // The name as typed: it is the administrator's own server, and Jellyfin's log says the same. Once per address and
    // window: a guesser's every try was a row more, and Jellyfin's own log has each.
    let failure = |app: &App| {
        if failed(app, ip) {
            let who = Actor { user_id: None, user_name: Some(username.chars().take(100).collect()), ip: Some(ip), key_id: None };
            audit::record(app, audit::Entry::new("sign_in_failed", who).outcome("failed"));
        }
        ApiError::new(StatusCode::UNAUTHORIZED, crate::i18n::t("server.auth.not_signed_in", &[]))
    };

    // Only a name that may use FinStats is put to Jellyfin, which counts every failure against the account (and locks it),
    // judges its "remote access" on FinStats' own address and logs FinStats as the one trying. Anybody else is told what a
    // wrong password is told, no sooner than Jellyfin would have told them. So is a real name when the server's minute is
    // full: told to wait, it was known to be real. The words tell everybody to try again in a minute, for the one who is right.
    let (settings, typed) = (app.settings(), username.to_string());
    let tried = app.db.call(move |c| may_try(c, &settings, &typed)).await? != Some(false);
    let Some(place) = tried.then(|| forward(&app).ok()).flatten() else {
        let typical = failure_time(&app).typical();
        // While Jellyfin cannot answer, what a name put to it is told, and no sooner than that took.
        if let Some(took) = unanswered(&app, jf.base()) {
            refuse_no_sooner(began, typical.max(took)).await;
            return Err(jellyfin_unreachable());
        }
        refuse_no_sooner(began, typical).await;
        return Err(failure(&app));
    };

    let base = jf.base().to_string();
    let jf = app.jellyfin_anonymous(&base);
    let (asked, asked_at) = (std::time::Instant::now(), db::now());
    let auth = match jf.authenticate(username, &body.password).await {
        Ok(a) => {
            saw_jellyfin(&app, &base, None);
            a
        }
        Err(AuthError::InvalidCredentials) => {
            saw_jellyfin(&app, &base, None);
            let typical = {
                let mut seen = failure_time(&app);
                seen.saw(asked.elapsed());
                seen.typical()
            };
            place.refused();
            refuse_no_sooner(began, typical).await;
            return Err(failure(&app));
        }
        Err(AuthError::Other(e)) => {
            saw_jellyfin(&app, &base, Some(began.elapsed()));
            tracing::warn!("login could not be checked against Jellyfin: {e:#}");
            // No sooner than a name refused here is told the same.
            let typical = failure_time(&app).typical();
            refuse_no_sooner(began, typical).await;
            return Err(jellyfin_unreachable());
        }
    };
    drop(place);
    let resp = let_in(&app, &headers, peer, jf, auth, asked_at, json!({})).await?;
    signed_in(&app, ip);
    Ok(resp)
}

/// What every sign-in ends in, whichever way Jellyfin was asked (a password, or a Quick Connect code it approved): the
/// Jellyfin session it made is ended at once, somebody Jellyfin keeps at home or who may not use FinStats is refused and
/// anybody else gets a session. One place, so that no way in forgets a rule another has.
///
/// `asked` is a moment Jellyfin's word on this person is no older than ([`remember_sign_in`]); `detail` goes into the audit
/// log. The limits are the caller's: what a sign-in that worked gives back is not the same for each ([`signed_in`]).
pub(crate) async fn let_in(app: &App, headers: &HeaderMap, peer: SocketAddr, jf: jellyfin::Jellyfin, auth: jellyfin::AuthResult, asked: i64, detail: Value) -> ApiResult<Response> {
    let ip = client_ip(app, headers, peer);
    // Not waited for: what Jellyfin said a moment ago is written down before it can grow old.
    let token = auth.access_token.clone();
    tokio::spawn(async move { jf.logout(&token).await });

    let actor = Actor { user_id: Some(auth.user_id.clone()), user_name: Some(auth.user_name.clone()), ip: Some(ip), key_id: None };
    let refused = |text: &str| {
        audit::record(app, audit::Entry::new("sign_in_refused", actor.clone()).outcome("refused").detail(detail.clone()));
        ApiError::new(StatusCode::FORBIDDEN, crate::i18n::t(text, &[]))
    };
    if !auth.remote_access {
        let judged = judged_ip(app, headers, peer);
        let local = app.db.call(move |c| judged.map(|ip| crate::network::home_for_who_is_kept_home(c, ip)).transpose()).await?;
        if kept_home(false, local) {
            return Err(refused("server.auth.home_only"));
        }
    }

    let (uid, is_admin, settings) = (auth.user_id.clone(), auth.is_admin, app.settings());
    let Some(perms) = app.db.call(move |c| perms_now(c, &uid, is_admin, &settings)).await? else {
        return Err(refused("server.auth.no_access"));
    };
    tracing::info!("{} signed in from {ip}", crate::collector::for_log(&auth.user_name));
    audit::record(app, audit::Entry::new("sign_in", actor).detail(detail));
    start_session(app, headers, ip, auth, perms, asked).await
}

/// `POST /api/auth/logout`: ends every session the browser sent, the `__Host-` cookie and each plain one. With two plain
/// cookies (one tossed in beside ours) `cookie_token` takes neither, and a sign-out that ended nothing answered `ok`.
pub async fn logout(State(app): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap) -> ApiResult<Response> {
    let mut hashes: Vec<String> = [HOST_COOKIE_NAME, COOKIE_NAME].iter().flat_map(|n| cookies_named(&headers, n)).map(|t| hash_token(&t)).collect();
    hashes.dedup();
    hashes.truncate(4);
    if !hashes.is_empty() {
        let ip = client_ip(&app, &headers, peer);
        let ended = app
            .db
            .call(move |c| {
                let mut ended = vec![];
                for hash in hashes {
                    let who: Option<(String, String)> = c
                        .query_row("DELETE FROM sessions WHERE token_hash = ?1 RETURNING user_id, user_name", [hash], |r| Ok((r.get(0)?, r.get(1)?)))
                        .optional()?;
                    if let Some((id, name)) = who {
                        audit::record_quietly(c, &audit::Entry::new("sign_out", Actor { user_id: Some(id.clone()), user_name: Some(name), ip: Some(ip), key_id: None }));
                        ended.push(id);
                    }
                }
                Ok(ended)
            })
            .await?;
        // The tab signing out is not the only one this session opened: every live connection of it closes now. Only that
        // person's, and only when a session ended, or anybody could make every open connection read its access again.
        for user_id in ended {
            app.live_feed.recheck_person(&user_id);
        }
    }
    let mut resp = Json(json!({ "ok": true })).into_response();
    set_session(&mut resp, "", 0, is_https(&app, &headers));
    Ok(resp)
}

pub async fn me(State(app): State<App>, user: AuthUser) -> ApiResult {
    let mut said = user_json(&app, &user.id, &user.name, user.is_admin, user.sees_connections(), user.perms).await;
    // A key that may not ask who is playing is not told how many are.
    if !user.opens(Group::NowPlaying, Level::Read) {
        said["now_playing"] = Value::Null;
    }
    // Nor one that may read no plays, when they began.
    if !user.opens(Group::Statistics, Level::Read) {
        said["first_day"] = Value::Null;
    }
    Ok(Json(json!({ "user": said })))
}

// ---------------------------------------------------------------- first-run setup

pub async fn status(State(app): State<App>) -> Json<Value> {
    let cfg = app.config.read().unwrap().clone();
    // How the collector is listening, so it can be checked from outside without reading a log. Shape
    // only: which of the four things it is doing, what is true on the wire, and how often it is
    // asking. Never who, never what: no names, no titles, not even how many sessions there are.
    // One read of memory: no request to Jellyfin, no query, nothing that could make this slow.
    let c = app.collector.read().unwrap().clone();
    Json(json!({
        "configured": cfg.is_some(),
        "version": env!("CARGO_PKG_VERSION"),
        "server_name": cfg.map(|c| c.server_name),
        "session_mode": c.session_mode,
        "socket_connected": c.socket_connected,
        "socket_subscribed": c.socket_subscribed,
        "poll_interval_s": c.poll_interval_s,
        // Counted at the gate every `/Sessions` read passes through, so it is what a packet capture
        // would count and not what the collector believes it asked for. Listening should be nearly
        // nothing; a play is one a second.
        "sessions_requests_last_min": crate::collector::sessions_reads_last_min(),
        "mode_since": (c.mode_since > 0).then(|| crate::dates::iso(c.mode_since)),
    }))
}

fn ensure_unconfigured(app: &App) -> Result<(), ApiError> {
    if app.is_configured() {
        return Err(ApiError::new(StatusCode::CONFLICT, crate::i18n::t("server.auth.already_set_up", &[])));
    }
    Ok(())
}

/// Letters and digits nobody misreads: no 0/O, 1/I/L.
const SETUP_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

/// A fresh install's one-time setup code, `XXXX-XXXX`, written to the log at start. Until setup is finished the wizard is
/// open to whoever reaches the port, who could otherwise point FinStats at a Jellyfin of their own and be its
/// administrator, or use the test to look around the network; the log is the owner's alone.
pub fn new_setup_code() -> String {
    let mut rng = rand::rng();
    let pick = |rng: &mut rand::rngs::ThreadRng| SETUP_ALPHABET[rand::RngExt::random_range(rng, 0..SETUP_ALPHABET.len())] as char;
    let half = |rng: &mut rand::rngs::ThreadRng| (0..4).map(|_| pick(rng)).collect::<String>();
    format!("{}-{}", half(&mut rng), half(&mut rng))
}

/// Whether `given` is the setup code, however it was typed (case, dash, spaces), compared in constant time.
fn setup_code_matches(expected: Option<&str>, given: &str) -> bool {
    let plain = |s: &str| s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect::<String>();
    let Some(expected) = expected.map(plain).filter(|e| !e.is_empty()) else { return false };
    let given = plain(given);
    expected.len() == given.len() && expected.bytes().zip(given.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

fn ensure_setup_code(app: &App, given: &str) -> Result<(), ApiError> {
    if setup_code_matches(app.setup_code.as_deref(), given) {
        return Ok(());
    }
    Err(ApiError::new(StatusCode::PRECONDITION_REQUIRED, crate::i18n::t("server.auth.setup_code", &[])))
}

#[derive(Deserialize)]
pub struct SetupTestBody {
    #[serde(default)]
    url: String,
    #[serde(default)]
    code: String,
}

pub async fn setup_test(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<SetupTestBody>,
) -> ApiResult {
    ensure_unconfigured(&app)?;
    check_rate_limit(&app, client_ip(&app, &headers, peer))?;
    ensure_setup_code(&app, &body.code)?;
    let url = jellyfin::normalize_url(&body.url).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let info = app
        .jellyfin_anonymous(&url)
        .public_info()
        .await
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(json!({ "server_name": info.server_name, "version": info.version, "id": info.id, "url": url })))
}

#[derive(Deserialize)]
pub struct SetupBody {
    #[serde(default)]
    url: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    code: String,
}

pub async fn setup(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<SetupBody>,
) -> ApiResult<Response> {
    ensure_unconfigured(&app)?;
    let ip = client_ip(&app, &headers, peer);
    check_rate_limit(&app, ip)?;
    ensure_setup_code(&app, &body.code)?;
    let url = jellyfin::normalize_url(&body.url).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let jf = app.jellyfin_anonymous(&url);
    let info = jf.public_info().await.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e.to_string()))?;

    let auth = match jf.authenticate(body.username.trim(), &body.password).await {
        Ok(a) => a,
        Err(AuthError::InvalidCredentials) => {
            return Err(ApiError::new(StatusCode::UNAUTHORIZED, crate::i18n::t("server.auth.wrong_password", &[])));
        }
        Err(AuthError::Other(e)) => return Err(ApiError::new(StatusCode::BAD_GATEWAY, e.to_string())),
    };
    if !auth.is_admin {
        jf.logout(&auth.access_token).await;
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            crate::i18n::t("server.auth.not_admin", &[]),
        ));
    }
    let key = jf.ensure_api_key(&auth.access_token).await;
    jf.logout(&auth.access_token).await;
    let api_key = key.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e.to_string()))?;

    // Two people finishing the wizard at once: the second finds it set up.
    let _finishing = app.sign_ins.setup_finishing.lock().await;
    ensure_unconfigured(&app)?;
    let cfg = JfConfig {
        url,
        api_key,
        server_name: info.server_name.unwrap_or_else(|| "Jellyfin".into()),
        server_version: info.version.unwrap_or_default(),
        from_env: false,
    };
    let (stored, server_id) = (cfg.clone(), info.id.clone());
    app.db
        .call(move |c| {
            db::set_setting(c, "jellyfin_url", &stored.url)?;
            db::set_setting(c, "jellyfin_api_key", &stored.api_key)?;
            crate::servers::heard(c, crate::ids::FIRST, Some(&stored.server_name), Some(&stored.server_version), server_id.as_deref())?;
            Ok(())
        })
        .await?;
    *app.config.write().unwrap() = Some(cfg);
    signed_in(&app, ip);
    tracing::info!("setup completed by {}", crate::collector::for_log(&auth.user_name));
    audit::record(&app, audit::Entry::new("setup_completed", Actor { user_id: Some(auth.user_id.clone()), user_name: Some(auth.user_name.clone()), ip: Some(ip), key_id: None }));
    app.wake.notify_waiters();

    // An administrator: anybody else was turned away above.
    start_session(&app, &headers, ip, auth, Perms::ALL, db::now()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Settings;

    /// Jellyfin keeps somebody without "allow remote connections" to the home network by the address that asks it, and at
    /// a sign-in through FinStats that is FinStats' own: so FinStats holds the real one to the same rule.
    #[test]
    fn somebody_jellyfin_keeps_at_home_signs_in_only_from_home() {
        assert!(kept_home(false, Some(false)), "from outside");
        assert!(kept_home(false, None), "from an address that cannot be judged");
        assert!(!kept_home(false, Some(true)), "from home");
        assert!(!kept_home(true, Some(false)), "Jellyfin lets them in from anywhere");
    }

    /// A proxy adds the address it saw to the end of `X-Forwarded-For` and keeps whatever the client
    /// sent in front of it, so only the last entry is the proxy's word. Reading the first let anybody
    /// pick a new address per sign-in attempt, and never meet the limit.
    #[test]
    fn behind_a_proxy_the_address_is_the_one_the_proxy_saw() {
        let mut app = crate::state::test_app();
        std::sync::Arc::get_mut(&mut app).unwrap().trust_proxy = Proxies::parse("1").unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "10.0.0.7, 203.0.113.9".parse().unwrap());
        let peer: SocketAddr = "127.0.0.1:40000".parse().unwrap();
        assert_eq!(client_ip(&app, &headers, peer).to_string(), "203.0.113.9");
        headers.insert("x-forwarded-for", "203.0.113.9".parse().unwrap());
        assert_eq!(client_ip(&app, &headers, peer).to_string(), "203.0.113.9");
        headers.insert("x-forwarded-for", "203.0.113.9, not-an-address".parse().unwrap());
        assert_eq!(client_ip(&app, &headers, peer).to_string(), "127.0.0.1", "a last entry that is not an address is not trusted");
        // Some proxies add a line of their own rather than extending the client's, and the client's then comes first.
        let mut headers = HeaderMap::new();
        headers.append("x-forwarded-for", "198.51.100.1".parse().unwrap());
        headers.append("x-forwarded-for", "203.0.113.9".parse().unwrap());
        assert_eq!(client_ip(&app, &headers, peer).to_string(), "203.0.113.9", "the client's own line was believed");
        // `1` believes a peer on this machine or this network, never one from outside: with the port open as well as the
        // proxy, anybody else picked their own address with the header.
        let outside: SocketAddr = "198.51.100.20:40000".parse().unwrap();
        assert_eq!(client_ip(&app, &headers, outside).to_string(), "198.51.100.20");
        // An entry with a port is the address before it.
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "203.0.113.9:51234".parse().unwrap());
        assert_eq!(client_ip(&app, &headers, peer).to_string(), "203.0.113.9");
        headers.insert("x-forwarded-for", "[2001:db8::7]:443".parse().unwrap());
        assert_eq!(client_ip(&app, &headers, peer).to_string(), "2001:db8::7");
    }

    /// Named proxies are believed and nobody else: the header is read from the right, past every hop that is a proxy
    /// named, and the first that is not is the client. Anything before it is whatever the client wrote.
    #[test]
    fn only_a_named_proxy_is_believed_and_its_hops_are_walked_from_the_right() {
        let mut app = crate::state::test_app();
        std::sync::Arc::get_mut(&mut app).unwrap().trust_proxy = Proxies::parse("172.18.0.0/16, 10.0.0.2").unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "198.51.100.1, 203.0.113.9, 10.0.0.2".parse().unwrap());
        let proxy: SocketAddr = "172.18.0.5:40000".parse().unwrap();
        assert_eq!(client_ip(&app, &headers, proxy).to_string(), "203.0.113.9", "two proxies, then the client");
        let other: SocketAddr = "192.168.1.10:40000".parse().unwrap();
        assert_eq!(client_ip(&app, &headers, other).to_string(), "192.168.1.10", "a peer outside the list is itself, whatever it says");
        headers.insert("x-forwarded-for", "10.0.0.2".parse().unwrap());
        assert_eq!(client_ip(&app, &headers, proxy).to_string(), "10.0.0.2", "nothing but proxies: the last one");
        assert!(Proxies::parse("10.0.0.0/33").is_err() && Proxies::parse("proxy.lan").is_err(), "a list FinStats cannot read is refused at start");
        assert_eq!(Proxies::parse("").unwrap(), Proxies::Off);
        assert_eq!(Proxies::parse("0").unwrap(), Proxies::Off);
        assert_eq!(Proxies::parse("false").unwrap(), Proxies::Off);
        assert_ne!(Proxies::parse("true").unwrap(), Proxies::Off);
    }

    /// Signing out with a cookie that opens nothing asks no open connection to re-read its access: anybody could do it
    /// in a loop, signed out, and each request cost a database read for every tab open anywhere.
    #[tokio::test]
    async fn a_sign_out_that_ends_no_session_asks_nobody_to_look_again() {
        let app = crate::state::test_app();
        let peer: SocketAddr = "192.0.2.7:4000".parse().unwrap();
        let with = |token: &str| {
            let mut h = HeaderMap::new();
            h.insert(axum::http::header::COOKIE, format!("{COOKIE_NAME}={token}").parse().unwrap());
            h
        };
        let (alice, bob) = (app.live_feed.seats.take("ua", None), app.live_feed.seats.take("ub", None));
        let before = app.live_feed.rechecks();
        logout(State(app.clone()), ConnectInfo(peer), with("not-a-session")).await.unwrap();
        assert!(!asked(&alice).await && !asked(&bob).await);
        let hash = hash_token("a-real-one");
        app.db.call(move |c| Ok(c.execute("INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES (?1, 'ua', 'alice', 0, 1, 9999999999)", [hash])?)).await.unwrap();
        logout(State(app.clone()), ConnectInfo(peer), with("a-real-one")).await.unwrap();
        assert!(asked(&alice).await, "the connections of the session that ended look");
        assert!(!asked(&bob).await, "and nobody else's");
        assert_eq!(app.live_feed.rechecks(), before, "not everybody's");
    }

    /// What Jellyfin says of somebody it has just let in: alice, no administrator, who may see every library from anywhere.
    fn alice_let_in() -> jellyfin::AuthResult {
        let policy = crate::access::policy(&json!({ "Policy": { "EnableAllFolders": true } }));
        jellyfin::AuthResult { user_id: "u1".into(), user_name: "alice".into(), is_admin: false, policy, remote_access: true, access_token: String::new() }
    }

    /// A session begun on https is marked so in its token, and one begun on http too, so the plain cookie name can refuse
    /// the first.
    #[tokio::test]
    async fn a_session_token_says_whether_it_was_begun_on_https() {
        let app = crate::state::test_app();
        let ip: IpAddr = "192.0.2.7".parse().unwrap();
        let token = |resp: Response| resp.headers().get(SET_COOKIE).unwrap().to_str().unwrap().split(';').next().unwrap().to_string();
        let mut https = HeaderMap::new();
        https.insert("origin", "https://stats.example.com".parse().unwrap());
        assert!(token(start_session(&app, &https, ip, alice_let_in(), Perms::default(), db::now()).await.unwrap()).starts_with("__Host-finstats_session=h"));
        assert!(token(start_session(&app, &HeaderMap::new(), ip, alice_let_in(), Perms::default(), db::now()).await.unwrap()).starts_with("finstats_session=p"));
    }

    /// A sign-out ends every session it was sent, two plain cookies included: answering `ok` while ending none left the
    /// browser signed in to whichever one won next.
    #[tokio::test]
    async fn a_sign_out_ends_every_session_it_was_sent() {
        let app = crate::state::test_app();
        let peer: SocketAddr = "192.0.2.7:4000".parse().unwrap();
        for t in ["p-one", "p-two"] {
            let hash = hash_token(t);
            app.db.call(move |c| Ok(c.execute("INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES (?1, 'ua', 'alice', 0, 1, 9999999999)", [hash])?)).await.unwrap();
        }
        let mut h = HeaderMap::new();
        h.insert(COOKIE, HeaderValue::from_static("finstats_session=p-one; finstats_session=p-two"));
        logout(State(app.clone()), ConnectInfo(peer), h).await.unwrap();
        let left: i64 = app.db.call(|c| Ok(c.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?)).await.unwrap();
        assert_eq!(left, 0);
    }

    /// A name that may not use FinStats is answered as a wrong password, and Jellyfin hears nothing of it.
    #[tokio::test]
    async fn a_name_that_may_not_sign_in_never_reaches_jellyfin() {
        let app = crate::state::test_app();
        let jellyfin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", jellyfin.local_addr().unwrap());
        *app.config.write().unwrap() = Some(JfConfig { url, api_key: "k".into(), server_name: "Jellyfin".into(), server_version: String::new(), from_env: false });
        app.db.call(|c| Ok(c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u2', 'bob', 0, 1);
                                             INSERT INTO task_runs(task, state, started_at, finished_at) VALUES ('sync_users', 'ok', 1, 2);")?)).await.unwrap();
        let peer: SocketAddr = "192.0.2.7:4000".parse().unwrap();
        for name in ["bob", "mallory"] {
            let body = Json(LoginBody { username: name.into(), password: "x".into() });
            let err = login(State(app.clone()), ConnectInfo(peer), HeaderMap::new(), body).await.expect_err("refused");
            assert_eq!((err.0, err.1), (StatusCode::UNAUTHORIZED, crate::i18n::t("server.auth.not_signed_in", &[])), "{name}");
        }
        let asked = crate::state::finstats_knock(&jellyfin, std::time::Duration::from_millis(50)).await;
        assert!(asked.is_none(), "Jellyfin was asked about a name that may not sign in");
    }

    /// A name Jellyfin gives back is written to the log with its control characters escaped: a line break in one wrote a
    /// line of its own, one that read like FinStats' own.
    #[tokio::test]
    async fn a_name_from_jellyfin_cannot_write_a_line_of_its_own_into_the_log() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        #[derive(Clone, Default)]
        struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let log = Log::default();
        let into = log.clone();
        let _quiet = tracing::subscriber::set_default(tracing_subscriber::fmt().with_ansi(false).with_writer(move || into.clone()).finish());
        let app = crate::state::test_app();
        let jellyfin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", jellyfin.local_addr().unwrap());
        tokio::spawn(async move {
            let user = json!({ "User": { "Id": "u1", "Name": "alice\nINFO finstats: mallory signed in", "Policy": { "IsAdministrator": true } }, "AccessToken": "t" }).to_string();
            while let Ok((mut sock, _)) = jellyfin.accept().await {
                let mut buf = vec![0u8; 8192];
                let _ = sock.read(&mut buf).await;
                let answer = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{user}", user.len());
                let _ = sock.write_all(answer.as_bytes()).await;
            }
        });
        *app.config.write().unwrap() = Some(JfConfig { url, api_key: "k".into(), server_name: "Jellyfin".into(), server_version: String::new(), from_env: false });
        let peer: SocketAddr = "192.0.2.9:4000".parse().unwrap();
        login(State(app.clone()), ConnectInfo(peer), HeaderMap::new(), Json(LoginBody { username: "alice".into(), password: "x".into() })).await.expect("signed in");
        let written = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert!(written.contains("signed in from"), "{written}");
        assert!(!written.lines().any(|l| l.starts_with("INFO finstats: mallory")), "{written}");
    }

    /// While Jellyfin cannot answer, a name put to it and a name refused here are told the same thing at the same time:
    /// the one was told at once that Jellyfin could not be reached, the other later that the password was wrong, and the
    /// difference told which names were somebody. Once Jellyfin answers again, so does everything else.
    #[tokio::test]
    async fn while_jellyfin_cannot_answer_every_name_is_told_the_same() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let app = crate::state::test_app();
        let jellyfin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", jellyfin.local_addr().unwrap());
        let up = std::sync::Arc::new(AtomicBool::new(false));
        let answering = up.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = jellyfin.accept().await {
                if !answering.load(Ordering::SeqCst) {
                    continue; // dropped unanswered
                }
                let mut buf = vec![0u8; 8192];
                let _ = sock.read(&mut buf).await;
                let _ = sock.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            }
        });
        *app.config.write().unwrap() = Some(JfConfig { url, api_key: "k".into(), server_name: "Jellyfin".into(), server_version: String::new(), from_env: false });
        app.db.call(|c| Ok(c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alice', 1, 1);
                                             INSERT INTO task_runs(task, state, started_at, finished_at) VALUES ('sync_users', 'ok', 1, 2);")?)).await.unwrap();
        let try_as = |name: &'static str, n: u8| {
            let app = app.clone();
            async move {
                let peer: SocketAddr = format!("192.0.2.{n}:4000").parse().unwrap();
                let began = std::time::Instant::now();
                let err = login(State(app), ConnectInfo(peer), HeaderMap::new(), Json(LoginBody { username: name.into(), password: "x".into() })).await.expect_err("refused");
                (err.0, began.elapsed())
            }
        };
        let soonest = failure_time(&app).typical().mul_f64(0.8);
        let (alice, took) = try_as("alice", 1).await;
        assert_eq!(alice, StatusCode::BAD_GATEWAY, "Jellyfin could not be asked");
        assert!(took >= soonest.min(failure_time(&app).typical().mul_f64(0.8)), "answered after {took:?}, sooner than a refusal");
        assert_eq!(try_as("mallory", 2).await.0, StatusCode::BAD_GATEWAY, "a name refused here is told what a name put to Jellyfin is");
        up.store(true, Ordering::SeqCst);
        assert_eq!(try_as("alice", 3).await.0, StatusCode::UNAUTHORIZED, "Jellyfin answers again");
        assert_eq!(try_as("mallory", 4).await.0, StatusCode::UNAUTHORIZED, "and so a name refused here is a wrong password again");
    }

    /// Sixty failed sign-ins a minute are all Jellyfin is asked to judge, and only real names are put to it: past them a
    /// real name was told to wait and an invented one that the password was wrong, and everybody's next try was refused
    /// only where the sixty had been real. Either said which names are somebody.
    #[tokio::test]
    async fn a_full_minute_tells_nothing_about_which_names_are_real() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let app = crate::state::test_app();
        let jellyfin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", jellyfin.local_addr().unwrap());
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = jellyfin.accept().await {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut buf = vec![0u8; 8192];
                let _ = sock.read(&mut buf).await;
                let _ = sock.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            }
        });
        *app.config.write().unwrap() = Some(JfConfig { url, api_key: "k".into(), server_name: "Jellyfin".into(), server_version: String::new(), from_env: false });
        app.db.call(|c| Ok(c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alice', 1, 1);
                                             INSERT INTO task_runs(task, state, started_at, finished_at) VALUES ('sync_users', 'ok', 1, 2);")?)).await.unwrap();
        for _ in 0..FAILURES_PER_MINUTE {
            forward(&app).unwrap().refused();
        }
        let mut told = vec![];
        for (n, name) in ["alice", "mallory"].into_iter().enumerate() {
            let peer: SocketAddr = format!("198.51.100.{}:4000", n + 1).parse().unwrap();
            let err = login(State(app.clone()), ConnectInfo(peer), HeaderMap::new(), Json(LoginBody { username: name.into(), password: "x".into() })).await.expect_err("refused");
            told.push((err.0, err.1));
        }
        assert_eq!(told[0], told[1]);
        assert_eq!(told[0].0, StatusCode::UNAUTHORIZED);
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 0, "Jellyfin was asked past the minute's sixty");
        assert!(told[0].1.contains("minute"), "somebody whose password is right is told what to do: {}", told[0].1);
    }

    /// Whether a connection was asked to read its access again.
    async fn asked(t: &crate::live::Ticket) -> bool {
        tokio::time::timeout(std::time::Duration::from_millis(20), t.recheck.notified()).await.is_ok()
    }

    /// A sign-in asks that person's own connections to look again only when it changed something they hold: their row
    /// (what Jellyfin just said about them), or an older session that gave way. Every sign-in asked every connection on
    /// the server, so somebody signing in in a loop with their own password made every open tab ask the database again.
    #[tokio::test]
    async fn a_sign_in_asks_its_own_connections_to_look_again_only_when_it_changed_something() {
        let app = crate::state::test_app();
        let (headers, ip): (HeaderMap, IpAddr) = (HeaderMap::new(), "192.0.2.7".parse().unwrap());
        let (alice, bob) = (app.live_feed.seats.take("u1", None), app.live_feed.seats.take("u2", None));
        let everybody = app.live_feed.rechecks();
        let sign_in = || start_session(&app, &headers, ip, alice_let_in(), Perms::default(), db::now());
        sign_in().await.unwrap();
        assert!(asked(&alice).await, "a row written for the first time");
        sign_in().await.unwrap();
        assert!(!asked(&alice).await, "nothing changed");
        for _ in 2..SESSIONS_PER_USER {
            sign_in().await.unwrap();
        }
        assert!(!asked(&alice).await, "thirty sessions, none given way");
        sign_in().await.unwrap();
        assert!(asked(&alice).await, "the oldest session gave way to the thirty-first");
        assert!(!asked(&bob).await);
        assert_eq!(app.live_feed.rechecks(), everybody, "nobody else was asked");
    }

    /// A sign-in of one's own takes back that attempt alone. Clearing the address's count let anybody with an account
    /// guess nine passwords, sign in as themselves, and guess nine more, for ever, at any account.
    #[test]
    fn a_sign_in_of_ones_own_does_not_forgive_the_guesses_before_it() {
        let app = crate::state::test_app();
        let ip: IpAddr = "192.0.2.7".parse().unwrap();
        for _ in 0..MAX_ATTEMPTS - 1 {
            check_rate_limit(&app, ip).unwrap();
        }
        check_rate_limit(&app, ip).unwrap();
        signed_in(&app, ip);
        check_rate_limit(&app, ip).unwrap();
        assert!(check_rate_limit(&app, ip).is_err(), "the guesses before a sign-in were forgotten");
    }

    /// One machine on IPv6 holds a whole /64 and may sign in from any address in it, so the limit is the /64's; an IPv4
    /// address written inside IPv6 is that address.
    #[test]
    fn the_sign_in_limit_counts_an_ipv6_network_as_one_address() {
        let app = crate::state::test_app();
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        for n in 0..MAX_ATTEMPTS {
            assert!(check_rate_limit(&app, ip(&format!("2001:db8::{:x}", n + 1))).is_ok());
        }
        assert!(check_rate_limit(&app, ip("2001:db8::ffff")).is_err(), "a new address in the same /64 began again");
        assert!(check_rate_limit(&app, ip("2001:db8:0:1::1")).is_ok(), "the next /64 is somebody else");
        for _ in 0..MAX_ATTEMPTS {
            let _ = check_rate_limit(&app, ip("192.0.2.7"));
        }
        assert!(check_rate_limit(&app, ip("::ffff:192.0.2.7")).is_err());
    }

    /// A flood of new addresses fills the limiter, and then a new one is refused rather than an old one forgotten:
    /// letting the oldest go meant ten thousand and one /64s, taken in turn, each forgotten before its tenth try, guessed
    /// without any limit.
    #[test]
    fn a_full_limiter_refuses_newcomers_rather_than_forgetting_the_spent() {
        let app = crate::state::test_app();
        let spent: IpAddr = "192.0.2.7".parse().unwrap();
        for _ in 0..MAX_ATTEMPTS {
            check_rate_limit(&app, spent).unwrap();
        }
        for n in 0..ATTEMPTS_REMEMBERED as u32 {
            let _ = check_rate_limit(&app, IpAddr::V4(std::net::Ipv4Addr::from(0x0a00_0000 + n)));
        }
        assert!(attempts(&app).remembered() <= ATTEMPTS_REMEMBERED, "it grew without end");
        assert!(check_rate_limit(&app, spent).is_err(), "an address that spent its tries was forgotten");
        assert!(check_rate_limit(&app, "198.51.100.1".parse().unwrap()).is_err(), "a newcomer was let in by forgetting another");
    }

    /// One network is often given a whole IPv6 /48 (65,536 /64s), so the /48 has a limit of its own, a few households wide.
    #[test]
    fn an_ipv6_48_has_a_wider_limit_of_its_own() {
        let app = crate::state::test_app();
        for n in 0..WIDE_ATTEMPTS {
            assert!(check_rate_limit(&app, format!("2001:db8:1:{:x}::1", n + 1).parse().unwrap()).is_ok(), "{n}");
        }
        assert!(check_rate_limit(&app, "2001:db8:1:ffff::1".parse().unwrap()).is_err(), "a fresh /64 in a spent /48");
        assert!(check_rate_limit(&app, "2001:db8:2::1".parse().unwrap()).is_ok(), "the next /48 is somebody else");
    }

    /// Past so many failures a minute on the whole server, nobody's attempt is forwarded until the minute has passed:
    /// the limit per address does nothing against a guesser with thousands of addresses.
    #[test]
    fn so_many_failures_a_minute_anywhere_stop_every_attempt() {
        let app = crate::state::test_app();
        for n in 0..FAILURES_PER_MINUTE as u32 {
            let ip = IpAddr::V4(std::net::Ipv4Addr::from(0x0a00_0000 + n));
            check_rate_limit(&app, ip).unwrap();
            forward(&app).unwrap().refused();
        }
        assert!(forward(&app).is_err());
        assert!(check_rate_limit(&app, "198.51.100.1".parse().unwrap()).is_ok(), "refused before its name was looked at, an address would learn that the sixty were real names");
    }

    /// Only an attempt put to Jellyfin counts against the server's minute. A name refused here costs Jellyfin nothing, and
    /// counted, sixty of them from six addresses kept everybody from signing in.
    #[test]
    fn refusals_never_put_to_jellyfin_do_not_fill_the_servers_minute() {
        let app = crate::state::test_app();
        for n in 0..FAILURES_PER_MINUTE as u32 {
            let ip = IpAddr::V4(std::net::Ipv4Addr::from(0x0a00_0000 + n / MAX_ATTEMPTS));
            check_rate_limit(&app, ip).unwrap();
            failed(&app, ip);
        }
        assert!(check_rate_limit(&app, "198.51.100.1".parse().unwrap()).is_ok());
        assert!(forward(&app).is_ok());
    }

    /// An attempt waiting on Jellyfin holds its place in the server's minute: checked only against the failures already
    /// answered, 500 guesses at once all went through.
    #[test]
    fn attempts_waiting_on_jellyfin_hold_their_place_in_the_servers_minute() {
        let app = crate::state::test_app();
        let mut waiting = vec![];
        for n in 0..FAILURES_PER_MINUTE as u32 {
            check_rate_limit(&app, IpAddr::V4(std::net::Ipv4Addr::from(0x0a00_0000 + n))).unwrap();
            waiting.push(forward(&app).unwrap());
        }
        assert!(forward(&app).is_err(), "one more was put to Jellyfin beside sixty under way");
        drop(waiting.pop());
        assert!(forward(&app).is_ok(), "an attempt Jellyfin accepted did not give its place back");
    }

    /// A failed sign-in is written to the audit log once per address and window: each try wrote a row, and a guesser's
    /// every try was a row more in the log.
    #[test]
    fn a_failure_is_audited_once_per_address_and_window() {
        let app = crate::state::test_app();
        let ip: IpAddr = "192.0.2.7".parse().unwrap();
        check_rate_limit(&app, ip).unwrap();
        assert!(failed(&app, ip), "the first");
        check_rate_limit(&app, ip).unwrap();
        assert!(!failed(&app, ip), "the second, in the same window");
        let other: IpAddr = "192.0.2.8".parse().unwrap();
        check_rate_limit(&app, other).unwrap();
        assert!(failed(&app, other), "another address's first");
    }

    /// A panic while the limiter or the failure time is held leaves its lock poisoned. Taken with `unwrap`, every sign-in,
    /// the wizard and every Quick Connect code after it panicked until a restart; what the lock holds is counts, as good
    /// after a panic as before it.
    #[test]
    fn a_poisoned_limiter_still_limits() {
        fn poison<T>(m: &std::sync::Mutex<T>) {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _held = m.lock();
                panic!("poisoned for the test");
            }));
            assert!(m.is_poisoned());
        }
        let app = crate::state::test_app();
        let ip: IpAddr = "192.0.2.7".parse().unwrap();
        poison(&app.sign_ins.attempts);
        for _ in 0..MAX_ATTEMPTS {
            check_rate_limit(&app, ip).unwrap();
        }
        assert!(check_rate_limit(&app, ip).is_err(), "and it still counts");
        assert!(failed(&app, ip), "the window's first failure");
        signed_in(&app, ip);
        forward(&app).unwrap().refused();
        poison(&app.sign_ins.failure_time);
        assert!(failure_time(&app).typical() <= FailureTime::LONGEST);
        poison(&app.sign_ins.unanswered);
        assert_eq!(unanswered(&app, "http://192.168.1.10:8096"), None);
    }

    /// What signing in remembers (how long Jellyfin takes to turn a password down, which Jellyfin is not answering) is
    /// one server's own. Kept by the process, every test's server shared it: one slow refusal in one test made every
    /// refusal in the tests beside it wait as long.
    #[test]
    fn what_signing_in_remembers_is_one_servers_own() {
        let (one, other) = (crate::state::test_app(), crate::state::test_app());
        failure_time(&one).saw(FailureTime::LONGEST);
        assert_eq!(failure_time(&one).typical(), FailureTime::LONGEST);
        assert_eq!(failure_time(&other).typical(), FailureTime::FIRST_GUESS, "another server waits as long as this one's Jellyfin took");
        saw_jellyfin(&one, "http://192.168.1.10:8096", Some(std::time::Duration::from_secs(3)));
        assert_eq!(unanswered(&one, "http://192.168.1.10:8096"), Some(std::time::Duration::from_secs(3)));
        assert_eq!(unanswered(&other, "http://192.168.1.10:8096"), None, "another server's Jellyfin is said not to answer");
        saw_jellyfin(&one, "http://192.168.1.10:8096", None);
        assert_eq!(unanswered(&one, "http://192.168.1.10:8096"), None);
    }

    /// A session cookie is Secure whenever the page signing in is on https. A proxy says so with `X-Forwarded-Proto`, but
    /// many never send it (nginx does not unless told to), and then a cookie good for thirty days went out without Secure.
    /// The browser says it too: a sign-in is a POST, which always carries the page's own `Origin`.
    #[test]
    fn a_session_cookie_is_secure_whenever_the_page_is_on_https() {
        let app = crate::state::test_app();
        let mut h = HeaderMap::new();
        assert!(!is_https(&app, &h));
        h.insert("origin", "https://stats.example.com".parse().unwrap());
        assert!(is_https(&app, &h), "a page on https, behind a proxy that says nothing");
        h.insert("origin", "http://192.168.1.10:8080".parse().unwrap());
        assert!(!is_https(&app, &h), "a page on plain http: a Secure cookie would never be kept");
        h.insert("x-forwarded-proto", "https".parse().unwrap());
        assert!(is_https(&app, &h));
    }

    /// Where FinStats knows it is reached by https (its public address is https, or a believed proxy says so), a session is
    /// taken only under the `__Host-` name and every session begins as an https one: the plain name could be tossed in by a
    /// sibling host, and the mark of where a session began was chosen by the very sign-in that made it.
    #[test]
    fn on_https_the_plain_cookie_name_is_never_taken() {
        let mut app = crate::state::test_app();
        let mut h = HeaderMap::new();
        h.insert(COOKIE, HeaderValue::from_static("finstats_session=p0123abcd"));
        assert_eq!(cookie_token(&h, true), None, "a plain cookie on https");
        assert_eq!(cookie_token(&h, false).as_deref(), Some("p0123abcd"), "on plain http it is the only name there is");
        assert!(!reached_by_https(&app, &h));
        h.insert("x-forwarded-proto", "https".parse().unwrap());
        // Saying https can only make the rule stricter, as for `is_https`: a proxy that passes on a Host of its own and is
        // not named in FINSTATS_TRUST_PROXY still serves the page on https, where a plain cookie is a sibling's.
        assert!(reached_by_https(&app, &h), "a proxy nobody named says so");
        let mut chain = HeaderMap::new();
        chain.insert("x-forwarded-proto", "https, http".parse().unwrap());
        assert!(reached_by_https(&app, &chain) && is_https(&app, &chain), "the first proxy's word, the browser's side, for both");
        let mut socket = HeaderMap::new();
        socket.insert("x-forwarded-proto", "wss".parse().unwrap());
        assert!(reached_by_https(&app, &socket), "the live channel's upgrade, as Traefik names it");
        let mut said_http = HeaderMap::new();
        said_http.insert("x-forwarded-proto", "http".parse().unwrap());
        assert!(!reached_by_https(&app, &said_http) && !is_https(&app, &said_http));
        std::sync::Arc::get_mut(&mut app).unwrap().trust_proxy = Proxies::parse("10.0.0.2").unwrap();
        assert!(reached_by_https(&app, &h), "a believed proxy says so");
        let plain = HeaderMap::new();
        assert!(!reached_by_https(&app, &plain) && !is_https(&app, &plain));
        let mut settings = app.settings();
        settings.public_url = "https://stats.example.com".into();
        *app.settings.write().unwrap() = settings;
        let mut public = HeaderMap::new();
        public.insert(HOST, "stats.example.com".parse().unwrap());
        assert!(reached_by_https(&app, &public), "asked for at the public address, which is https");
        assert!(is_https(&app, &public), "a session begun there without a word of https on the request is still an https one");
        // The same install reached over plain http at its own address in the house: the browser could never hold a
        // `__Host-` cookie there, so the plain name is the only one, and refusing it locked everybody out.
        let mut inside = HeaderMap::new();
        inside.insert(HOST, "192.168.1.10:8080".parse().unwrap());
        assert!(!reached_by_https(&app, &inside) && !is_https(&app, &inside));
    }

    /// The setup code is eight letters and digits nobody misreads, and is taken however it is typed.
    #[test]
    fn the_setup_code_is_taken_however_it_is_typed_and_nothing_else_is() {
        let code = new_setup_code();
        assert_eq!(code.len(), 9);
        assert_eq!(&code[4..5], "-");
        assert!(code.bytes().filter(|b| *b != b'-').all(|b| SETUP_ALPHABET.contains(&b)), "{code}");
        assert_ne!(new_setup_code(), new_setup_code());
        let right = Some("7KQ2-M9XD");
        for typed in ["7KQ2-M9XD", "7kq2m9xd", " 7KQ2 M9XD "] {
            assert!(setup_code_matches(right, typed), "{typed:?}");
        }
        for typed in ["", "7KQ2-M9XE", "7KQ2", "7KQ2-M9XD-7KQ2"] {
            assert!(!setup_code_matches(right, typed), "{typed:?}");
        }
        assert!(!setup_code_matches(None, ""), "no code at all opens nothing");
    }

    fn grants(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|k| k.to_string()).collect()
    }

    #[test]
    fn administrators_hold_everything_and_need_no_grant() {
        assert_eq!(effective(true, &[], &Settings::default()), Some(Perms::ALL));
    }

    #[test]
    fn nobody_else_gets_in_unless_allowed() {
        let closed = Settings::default();
        assert_eq!(effective(false, &[], &closed), None);
        // Holding a viewing permission is not an invitation: sign-in is its own grant.
        assert_eq!(effective(false, &grants(&["see_everyone"]), &closed), None);
        assert_eq!(effective(false, &grants(&["sign_in"]), &closed), Some(Perms::default()));
    }

    #[test]
    fn defaults_and_personal_grants_add_up() {
        let open = Settings { allow_user_login: true, default_permissions: grants(&["see_everyone"]), ..Settings::default() };
        assert_eq!(effective(false, &[], &open), Some(Perms { see_everyone: true, ..Perms::default() }));
        let p = effective(false, &grants(&["see_network", "bogus"]), &open).unwrap();
        assert_eq!(p, Perms { see_everyone: true, see_network: true, ..Perms::default() });
        assert!(!p.manage && !p.see_server);
    }

    #[test]
    fn unknown_default_permissions_are_rejected() {
        let s = Settings { default_permissions: grants(&["see_everyone", "root"]), ..Settings::default() };
        assert!(s.validate().is_err());
        assert!(Settings { default_permissions: grants(&["manage"]), ..Settings::default() }.validate().is_ok());
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;
    use crate::db::rusqlite::Connection;
    use crate::state::Settings;

    fn conn() -> Connection {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alice', 1, 1), ('u2', 'bob', 0, 1);
             INSERT INTO user_permissions(user_id, permissions, updated_at) VALUES ('u2', '[\"see_everyone\"]', 1);",
        )
        .unwrap();
        c
    }
    fn open() -> Settings {
        Settings { allow_user_login: true, ..Default::default() }
    }

    /// A key of this person's, with these permissions, for everybody's data or their own: its id and its secret.
    fn key_for(c: &Connection, uid: &str, permissions: &[&str], everyone: bool) -> (i64, String) {
        let (token, hash) = new_secret();
        c.execute(
            "INSERT INTO api_keys(token_hash, user_id, name, permissions, everyone, created_at) VALUES (?1, ?2, 'laptop', ?3, ?4, 1000)",
            params![hash, uid, json!(permissions).to_string(), everyone],
        )
        .unwrap();
        (c.last_insert_rowid(), token)
    }
    /// One with everything there is, for everybody.
    fn whole_key(c: &Connection, uid: &str) -> (i64, String) {
        let all = KeyGrant::everything().can.names();
        key_for(c, uid, &all.iter().map(String::as_str).collect::<Vec<_>>(), true)
    }
    fn at_home() -> Whence {
        let ip = "192.168.1.10".parse().ok();
        Whence { ip, judged: ip, home: Some(true), in_address: false }
    }
    /// A request with this key, from home, to a route.
    fn knock(c: &Connection, settings: &Settings, token: &str, now: i64, method: &str, path: &str) -> Result<AuthUser, Turned> {
        resolve_key_in(c, settings, token, now, &at_home(), grants::route(method, path)).unwrap()
    }
    fn me(c: &Connection, settings: &Settings, token: &str, now: i64) -> Result<AuthUser, Turned> {
        knock(c, settings, token, now, "GET", "/auth/me")
    }

    /// Somebody Jellyfin keeps to the home network is kept there on every request, not only at sign-in: a session or key
    /// is refused from outside, as Jellyfin refuses every request of theirs from there, and from an address that cannot
    /// be judged. Checked at sign-in alone, a cookie or key carried out of the house opened everything from anywhere.
    #[test]
    fn somebody_kept_home_is_kept_home_on_every_request() {
        let c = conn();
        c.execute("UPDATE users SET remote_access = 0 WHERE id = 'u2'", []).unwrap();
        c.execute("INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES (?1, 'u2', 'bob', 0, 1, 9999999999)", [hash_token("bob-cookie")]).unwrap();
        let (_, key) = whole_key(&c, "u2");
        assert!(resolve_session_in(&c, &open(), "bob-cookie", 1000, Some(true)).unwrap().is_some(), "at home");
        assert!(resolve_session_in(&c, &open(), "bob-cookie", 1000, Some(false)).unwrap().is_none(), "a session from outside");
        assert!(resolve_session_in(&c, &open(), "bob-cookie", 1000, None).unwrap().is_none(), "a session from an address nobody can judge");
        assert!(me(&c, &open(), &key, 1000).is_ok());
        let outside = Whence { home: Some(false), ..at_home() };
        assert_eq!(resolve_key_in(&c, &open(), &key, 1000, &outside, grants::route("GET", "/auth/me")).unwrap().err(), Some(Turned::Unknown), "a key from outside");
        c.execute("UPDATE users SET remote_access = 1 WHERE id = 'u2'", []).unwrap();
        assert!(resolve_session_in(&c, &open(), "bob-cookie", 1000, Some(false)).unwrap().is_some(), "let out again by Jellyfin");
    }

    /// Behind a proxy FinStats does not believe, every request is the proxy's own private address, which is home: the rule
    /// for who is kept home has no address to judge then, rather than one that lets everybody in.
    #[test]
    fn an_unbelieved_proxy_leaves_nothing_to_judge_home_by() {
        let app = crate::state::test_app();
        let peer: SocketAddr = "172.18.0.2:5000".parse().unwrap();
        let mut h = HeaderMap::new();
        assert_eq!(judged_ip(&app, &h, peer), Some("172.18.0.2".parse().unwrap()), "no proxy at all: the peer is itself");
        h.insert("x-forwarded-for", "203.0.113.5".parse().unwrap());
        assert_eq!(judged_ip(&app, &h, peer), None, "a proxy nobody named");
        let mut app = app;
        std::sync::Arc::get_mut(&mut app).unwrap().trust_proxy = Proxies::parse("172.18.0.0/16").unwrap();
        assert_eq!(judged_ip(&app, &h, peer), Some("203.0.113.5".parse().unwrap()), "a proxy named: the address it saw");
        // A proxy that does not say whose request it passes on: its own address is nobody's home.
        for (name, value) in [("x-forwarded-for", "unknown"), ("x-forwarded-proto", "https"), ("x-forwarded-host", "f.example"), ("x-real-ip", "203.0.113.5"), ("forwarded", "for=203.0.113.5"), ("via", "1.1 proxy")] {
            let mut h = HeaderMap::new();
            h.insert(name, value.parse().unwrap());
            assert_eq!(judged_ip(&app, &h, peer), None, "a believed proxy that sent only {name}: {value}");
            assert_eq!(judged_ip(&crate::state::test_app(), &h, peer), None, "one nobody named, only {name}");
        }
    }

    /// A key with everything is its maker on the routes that ask for it, and no more, whoever the maker is now.
    #[test]
    fn a_key_with_everything_is_its_maker_and_never_more() {
        let c = conn();
        c.execute("INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES (?1, 'u2', 'bob', 0, 1, 9999999999)", [hash_token("cookie-token")]).unwrap();
        let (_, key) = whole_key(&c, "u2");
        let by_session = resolve_session_in(&c, &open(), "cookie-token", 1000, Some(true)).unwrap().expect("the session is good");
        let by_key = me(&c, &open(), &key, 1000).expect("the key is good");
        assert_eq!((by_key.id.as_str(), by_key.name.as_str(), by_key.is_admin, by_key.perms), (by_session.id.as_str(), by_session.name.as_str(), by_session.is_admin, by_session.perms));
        assert!(by_key.perms.see_everyone && !by_key.perms.manage);
        assert_eq!(by_session.credential, Credential::Session);
        assert_eq!(by_key.key_id(), Some(1));
        // What it lists and bob does not hold is not in what it opens either.
        assert!(by_key.opens(Group::Activity, Level::Read) && !by_key.opens(Group::Activity, Level::Edit) && !by_key.opens(Group::Server, Level::Read));
        for r in grants::ROUTES {
            if let Ok(u) = knock(&c, &open(), &key, 1000, r.method, r.path) {
                assert!(u.perms.within(by_session.perms), "{} {} gave bob's key {:?}", r.method, r.path, u.perms);
            }
        }
        // An administrator's is an administrator's, read live from the users table.
        let (_, admin) = whole_key(&c, "u1");
        assert_eq!(knock(&c, &open(), &admin, 1000, "PUT", "/settings").unwrap().perms, Perms::ALL);
        c.execute_batch("UPDATE users SET is_admin = 0 WHERE id = 'u1'").unwrap();
        let demoted = knock(&c, &open(), &admin, 1000, "PUT", "/settings").unwrap();
        assert_eq!((demoted.perms, demoted.is_admin, demoted.opens(Group::Audit, Level::Read)), (Perms::default(), false, false), "demoted, the key demotes with them");
    }

    /// The whole table, with a key for each permission there is: it opens its own routes and no other.
    #[test]
    fn a_key_opens_the_routes_it_was_given_and_no_other() {
        use crate::grants::Takes;
        let c = conn();
        for group in Group::ALL {
            for level in group.levels() {
                let (_, key) = key_for(&c, "u1", &[&grants::name(group, level)], true);
                for r in grants::ROUTES {
                    let got = knock(&c, &open(), &key, 1000, r.method, r.path).map(|_| ());
                    let covers = |g: Group, l: Level| g == group && (l == level || level == Level::Edit);
                    let want = match r.takes {
                        Takes::AnyKey => Ok(()),
                        Takes::One(g, l) if covers(g, l) => Ok(()),
                        Takes::Either(gs) if gs.iter().any(|g| covers(*g, Level::Read)) => Ok(()),
                        Takes::One(g, l) => Err(Turned::Lacks(g, l)),
                        Takes::Either(gs) => Err(Turned::Lacks(gs[0], Level::Read)),
                        Takes::Open | Takes::Session => Err(Turned::Session),
                    };
                    assert_eq!(got, want, "{} at {} {}", grants::name(group, level), r.method, r.path);
                }
            }
        }
        // A route the table does not have is nobody's, though the key has everything.
        let (_, whole) = whole_key(&c, "u1");
        assert_eq!(resolve_key_in(&c, &open(), &whole, 1000, &at_home(), None).unwrap().err(), Some(Turned::Session));
    }

    /// An administrator's key for their own data is not a way to everybody's: they are still an administrator, and what
    /// is asked by that alone must ask whose data the key is for as well.
    #[test]
    fn an_administrators_key_for_their_own_data_sees_only_theirs() {
        let c = conn();
        let (_, key) = key_for(&c, "u1", &["activity:read", "recap:read", "keys:read"], false);
        for path in ["/activity", "/recap", "/keys", "/auth/me"] {
            let u = knock(&c, &open(), &key, 1000, "GET", path).unwrap();
            assert!(u.is_admin && !u.perms.see_everyone && !u.admin_of_everyone() && !u.sees_connections(), "{path}");
        }
        let (_, both) = key_for(&c, "u1", &["activity:read", "connections:read"], true);
        let u = knock(&c, &open(), &both, 1000, "GET", "/activity").unwrap();
        assert!(u.admin_of_everyone() && u.sees_connections());
    }

    /// A key from before permissions, made by somebody with none: it had `full`, which was their own rights and is still.
    #[test]
    fn a_key_from_before_permissions_opens_no_more_than_its_maker() {
        let c = Connection::open_in_memory().unwrap();
        for m in &crate::db::MIGRATIONS[..44] {
            c.execute_batch(m).unwrap();
        }
        let ((full, full_hash), (cal, cal_hash)) = (new_secret(), new_secret());
        c.execute_batch(&format!(
            "INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u3', 'carol', 0, 1);
             INSERT INTO api_keys(token_hash, user_id, name, scope, created_at) VALUES ('{full_hash}', 'u3', 'script', 'full', 1), ('{cal_hash}', 'u3', 'phone', 'calendar', 1);"
        ))
        .unwrap();
        for m in &crate::db::MIGRATIONS[44..] {
            c.execute_batch(m).unwrap();
        }
        for r in grants::ROUTES {
            if let Ok(u) = knock(&c, &open(), &full, 1000, r.method, r.path) {
                assert_eq!(u.perms, Perms::default(), "{} {}", r.method, r.path);
            }
        }
        assert!(knock(&c, &open(), &full, 1000, "GET", "/activity").is_ok() && knock(&c, &open(), &full, 1000, "POST", "/me/watchlist").is_ok());
        let in_address = Whence { in_address: true, ..at_home() };
        assert!(resolve_key_in(&c, &open(), &cal, 1000, &in_address, grants::route("GET", "/calendar.ics")).unwrap().is_ok(), "a calendar that subscribed before still syncs");
        assert_eq!(resolve_key_in(&c, &open(), &full, 1000, &in_address, grants::route("GET", "/calendar.ics")).unwrap().err(), Some(Turned::InAddress));
    }

    #[test]
    fn a_key_is_used_from_the_addresses_it_names_and_no_other() {
        let c = conn();
        let (id, key) = key_for(&c, "u2", &["activity:read"], false);
        let door = grants::route("GET", "/activity");
        let from = |ip: &str, now: i64| {
            let ip = ip.parse().ok();
            resolve_key_in(&c, &open(), &key, now, &Whence { ip, judged: ip, home: None, in_address: false }, door).unwrap().map(|_| ())
        };
        let refusals = || c.query_row("SELECT COUNT(*) FROM audit WHERE kind = 'key_refused' AND key_id = ?1 AND outcome = 'refused'", [id], |r| r.get::<_, i64>(0)).unwrap();
        let last = || c.query_row("SELECT last_used_at FROM api_keys WHERE id = ?1", [id], |r| r.get::<_, Option<i64>>(0)).unwrap();
        c.execute(r#"UPDATE api_keys SET ip_allow = '["192.168.1.0/24"]', ip_deny = '["192.168.1.7"]' WHERE id = ?1"#, [id]).unwrap();
        assert_eq!(from("203.0.113.5", 2000), Err(Turned::Address));
        assert_eq!(from("192.168.1.7", 2001), Err(Turned::Address), "refused wins over allowed");
        assert_eq!((last(), refusals()), (None, 1), "no use of it, and one entry for the hour");
        assert_eq!(from("192.168.1.8", 2002), Ok(()));
        assert_eq!(last(), Some(2002));
        assert_eq!(from("203.0.113.5", 2000 + REFUSED_EVERY_S), Err(Turned::Address));
        assert_eq!(refusals(), 2, "an hour later it is told again");
        // An address nobody can judge is none of them, whichever list there is.
        let unjudged = Whence { ip: "192.168.1.8".parse().ok(), ..Default::default() };
        assert_eq!(resolve_key_in(&c, &open(), &key, 2003, &unjudged, door).unwrap().err(), Some(Turned::Address));
        c.execute("UPDATE api_keys SET ip_allow = '[]' WHERE id = ?1", [id]).unwrap();
        assert_eq!(resolve_key_in(&c, &open(), &key, 2003, &unjudged, door).unwrap().err(), Some(Turned::Address));
        assert_eq!(from("203.0.113.5", 2003), Ok(()), "only the refused one is refused");
        // A list that cannot be read lets nobody in.
        c.execute("UPDATE api_keys SET ip_deny = '[\"nas\"]' WHERE id = ?1", [id]).unwrap();
        assert_eq!(from("203.0.113.5", 2004), Err(Turned::Address));
    }

    #[test]
    fn a_key_opens_nothing_before_it_begins() {
        let c = conn();
        let (id, key) = key_for(&c, "u2", &["activity:read"], false);
        c.execute("UPDATE api_keys SET starts_at = 2000, expires_at = 3000 WHERE id = ?1", [id]).unwrap();
        assert_eq!(me(&c, &open(), &key, 1999).err(), Some(Turned::Unknown));
        assert!(me(&c, &open(), &key, 2000).is_ok() && me(&c, &open(), &key, 2999).is_ok());
        assert_eq!(me(&c, &open(), &key, 3000).err(), Some(Turned::Unknown));
    }

    /// The refusal names what is missing, as the selector and as the API write it.
    #[test]
    fn a_refusal_names_the_permission_that_is_missing() {
        let e = ApiError::from(Turned::Lacks(Group::Activity, Level::Read));
        assert_eq!(e.0, StatusCode::FORBIDDEN);
        assert!(e.1.contains("Activity: Read (activity:read)"), "{}", e.1);
        for (why, status) in [(Turned::Unknown, 401), (Turned::Address, 403), (Turned::InAddress, 403), (Turned::Session, 403)] {
            let e = ApiError::from(why);
            assert_eq!(e.0.as_u16(), status);
            assert!(!e.1.starts_with("server."), "{}", e.1);
        }
    }

    /// Through the router itself: the path it matched is the one the table is asked for, a value in it and all.
    #[tokio::test]
    async fn the_router_asks_the_table_for_the_route_it_matched() {
        use tower_service::Service;
        let app = crate::state::test_app();
        let key = app
            .db
            .call(|c| {
                c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alice', 1, 1)")?;
                Ok(key_for(c, "u1", &["activity:read"], true).1)
            })
            .await
            .unwrap();
        let mut router = crate::api::router(app.clone());
        let mut status = async |method: &str, path: &str| {
            let req = axum::http::Request::builder().method(method).uri(path).header(AUTHORIZATION, format!("Bearer {key}")).body(axum::body::Body::empty()).unwrap();
            let r = router.call(req).await.unwrap();
            let code = r.status().as_u16();
            (code, String::from_utf8_lossy(&axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap()).into_owned())
        };
        assert_eq!(status("GET", "/api/activity").await.0, 200);
        assert_eq!(status("GET", "/api/activity/7").await.0, 404, "let in, and there is no such play");
        let (code, words) = status("GET", "/api/users").await;
        assert!(code == 403 && words.contains("statistics:read"), "{code} {words}");
        assert_eq!(status("PUT", "/api/activity/7").await.0, 403);
        assert_eq!(status("POST", "/api/keys").await.0, 403);
        assert_eq!(status("GET", "/api/auth/me").await.0, 200);
        let (code, me) = status("GET", "/api/keys/verify").await;
        let me: Value = serde_json::from_str(&me).unwrap();
        assert_eq!((code, &me["permissions"], &me["people"], &me["user"]["name"]), (200, &json!(["activity:read"]), &json!("everyone"), &json!("alice")));
    }

    /// Making, changing and revoking keys, a destination of one's own and a public profile are done with a session:
    /// a key that holds everything is told so by the route table, in one sentence, before any of their handlers runs.
    #[tokio::test]
    async fn what_is_only_ever_done_with_a_session_refuses_a_key_in_one_sentence() {
        use tower_service::Service;
        let app = crate::state::test_app();
        let key = app
            .db
            .call(|c| {
                c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alice', 1, 1)")?;
                Ok(whole_key(c, "u1").1)
            })
            .await
            .unwrap();
        let mut router = crate::api::router(app.clone());
        let told = ApiError::from(Turned::Session);
        assert_eq!(told.1, crate::i18n::t("server.keys.session_needed", &[]));
        for (method, path) in [
            ("POST", "/api/keys"), ("PUT", "/api/keys/7"), ("POST", "/api/keys/7/roll"), ("DELETE", "/api/keys/7"), ("POST", "/api/keys/templates"), ("DELETE", "/api/keys/templates/7"),
            ("POST", "/api/notifications/targets"), ("PUT", "/api/notifications/targets/7"), ("DELETE", "/api/notifications/targets/7"),
            ("PUT", "/api/me/public-profile"), ("POST", "/api/me/public-profile/reset"),
        ] {
            let req = axum::http::Request::builder().method(method).uri(path).header(AUTHORIZATION, format!("Bearer {key}")).header("content-type", "application/json").body(axum::body::Body::from("{}")).unwrap();
            let r = router.call(req).await.unwrap();
            let status = r.status();
            let said: Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap()).unwrap_or_default();
            assert_eq!((status, said["error"].as_str()), (told.0, Some(told.1.as_str())), "{method} {path}");
        }
    }

    /// The four gates over a signed-in request ask one thing each, and refuse in their own words: a permission for
    /// three of them, which an administrator holds with the rest, and being an administrator for the fourth, which no
    /// permission stands in for.
    #[tokio::test]
    async fn each_gate_asks_one_thing_and_refuses_in_its_own_words() {
        let app = crate::state::test_app();
        app.db
            .call(|c| {
                c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alice', 1, 1), ('u2', 'bob', 0, 1)")?;
                for (token, id, name) in [("alice-cookie", "u1", "alice"), ("bob-cookie", "u2", "bob")] {
                    c.execute("INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES (?1, ?2, ?3, 0, 1, 9999999999)", params![hash_token(token), id, name])?;
                }
                Ok(())
            })
            .await
            .unwrap();
        let bob_holds = async |held: Vec<&'static str>| {
            let stored = json!(held).to_string();
            app.db.call(move |c| Ok(c.execute("INSERT OR REPLACE INTO user_permissions(user_id, permissions, updated_at) VALUES ('u2', ?1, 1)", [stored])?)).await.unwrap();
        };
        let asked_with = |cookie: &str| axum::http::Request::builder().header(COOKIE, format!("{COOKIE_NAME}={cookie}")).body(()).unwrap().into_parts().0;
        macro_rules! through {
            ($gate:ident, $cookie:literal) => {
                $gate::from_request_parts(&mut asked_with($cookie), &app).await.map(|g| g.0.name).map_err(|e| (e.0, e.1))
            };
        }
        let refusal = |e: ApiError| (e.0, e.1);
        let others = |own: &str| GRANTABLE.into_iter().filter(|g| *g != own).collect::<Vec<_>>();

        bob_holds(others("manage")).await;
        assert_eq!(through!(Manager, "bob-cookie"), Err(refusal(ApiError::not_permitted("manage FinStats"))));
        bob_holds(vec![SIGN_IN, "manage"]).await;
        assert_eq!(through!(Manager, "bob-cookie"), Ok("bob".to_string()));

        bob_holds(others("see_server")).await;
        assert_eq!(through!(ServerViewer, "bob-cookie"), Err(refusal(ApiError::not_permitted("see the server"))));
        bob_holds(vec![SIGN_IN, "see_server"]).await;
        assert_eq!(through!(ServerViewer, "bob-cookie"), Ok("bob".to_string()));

        bob_holds(others("see_downloads")).await;
        assert_eq!(through!(DownloadsViewer, "bob-cookie"), Err(refusal(ApiError::not_permitted("see what is downloading"))));
        bob_holds(vec![SIGN_IN, "see_downloads"]).await;
        assert_eq!(through!(DownloadsViewer, "bob-cookie"), Ok("bob".to_string()));

        bob_holds(GRANTABLE.to_vec()).await;
        assert_eq!(through!(JellyfinAdmin, "bob-cookie"), Err(refusal(ApiError::forbidden())), "everything there is to grant makes nobody an administrator");
        for gate in [through!(Manager, "alice-cookie"), through!(ServerViewer, "alice-cookie"), through!(DownloadsViewer, "alice-cookie"), through!(JellyfinAdmin, "alice-cookie")] {
            assert_eq!(gate, Ok("alice".to_string()));
        }
        // Nobody signed in is told to sign in, by every one of them, before anything about what they may do.
        assert_eq!(through!(Manager, "no-such-session").unwrap_err().0, StatusCode::UNAUTHORIZED);
        assert_eq!(through!(JellyfinAdmin, "no-such-session").unwrap_err().0, StatusCode::UNAUTHORIZED);
    }

    /// An import writes other people's history (their stats, their recap, a day later their public profile), the
    /// Tautulli board lists every Jellyfin user, and a lost title is listed from everybody's plays of it: each handler
    /// had to remember to ask for see_everyone after the gate had asked for manage, and the next one written without
    /// that line wrote other people's plays with manage alone.
    #[tokio::test]
    async fn working_on_everybodys_history_takes_see_everyone_as_well_as_manage() {
        let app = crate::state::test_app();
        app.db
            .call(|c| {
                c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u1', 'alice', 1, 1), ('u2', 'bob', 0, 1)")?;
                for (token, id, name) in [("alice-cookie", "u1", "alice"), ("bob-cookie", "u2", "bob")] {
                    c.execute("INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES (?1, ?2, ?3, 0, 1, 9999999999)", params![hash_token(token), id, name])?;
                }
                Ok(())
            })
            .await
            .unwrap();
        let bob_holds = async |held: Vec<&'static str>| {
            let stored = json!(held).to_string();
            app.db.call(move |c| Ok(c.execute("INSERT OR REPLACE INTO user_permissions(user_id, permissions, updated_at) VALUES ('u2', ?1, 1)", [stored])?)).await.unwrap();
        };
        let asked_with = |cookie: &str| axum::http::Request::builder().header(COOKIE, format!("{COOKIE_NAME}={cookie}")).body(()).unwrap().into_parts().0;
        let through = async |cookie: &str| Historian::from_request_parts(&mut asked_with(cookie), &app).await.map(|g| g.0.name).map_err(|e| (e.0, e.1));
        let refusal = |e: ApiError| (e.0, e.1);
        let (manage, everyone) = (ApiError::not_permitted("manage FinStats"), ApiError::not_permitted("see other people's statistics"));
        assert_ne!(manage.1, everyone.1, "each of the two is refused in its own words");

        bob_holds(vec![SIGN_IN, "manage"]).await;
        assert_eq!(through("bob-cookie").await, Err(refusal(everyone)), "manage alone");
        bob_holds(GRANTABLE.into_iter().filter(|g| *g != "manage").collect()).await;
        assert_eq!(through("bob-cookie").await, Err(refusal(ApiError::not_permitted("manage FinStats"))), "everything but manage");
        bob_holds(vec![SIGN_IN]).await;
        assert_eq!(through("bob-cookie").await, Err(refusal(manage)), "with neither, manage is what they are told of first");
        bob_holds(vec![SIGN_IN, "manage", "see_everyone"]).await;
        assert_eq!(through("bob-cookie").await, Ok("bob".to_string()));
        assert_eq!(through("alice-cookie").await, Ok("alice".to_string()), "an administrator holds both");
        assert_eq!(through("no-such-session").await.unwrap_err().0, StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn a_session_follows_the_user_as_jellyfin_has_them_now() {
        let c = conn();
        c.execute("INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES (?1, 'u1', 'alice', 1, 1, 9999999999)", [hash_token("alice-cookie")]).unwrap();
        assert_eq!(resolve_session_in(&c, &open(), "alice-cookie", 1000, Some(true)).unwrap().unwrap().perms, Perms::ALL);
        c.execute_batch("UPDATE users SET is_admin = 0 WHERE id = 'u1'").unwrap();
        let demoted = resolve_session_in(&c, &open(), "alice-cookie", 1000, Some(true)).unwrap().expect("a demoted administrator may still sign in");
        assert!(!demoted.is_admin && demoted.perms == Perms::default(), "demoted in Jellyfin, the session signed in as an administrator demotes with them");
        c.execute_batch("UPDATE users SET is_disabled = 1 WHERE id = 'u1'").unwrap();
        assert!(resolve_session_in(&c, &open(), "alice-cookie", 1000, Some(true)).unwrap().is_none(), "disabled in Jellyfin");
        c.execute_batch("UPDATE users SET is_disabled = 0, removed = 1 WHERE id = 'u1'").unwrap();
        assert!(resolve_session_in(&c, &open(), "alice-cookie", 1000, Some(true)).unwrap().is_none(), "removed from Jellyfin");
        // The wizard signs its administrator in before the first read of the users has written their row:
        // until there is one, the session is what Jellyfin said at sign-in.
        c.execute("INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES (?1, 'u9', 'carol', 1, 1, 9999999999)", [hash_token("carol-cookie")]).unwrap();
        let first = resolve_session_in(&c, &open(), "carol-cookie", 1000, Some(true)).unwrap().expect("no users row yet");
        assert!(first.is_admin && first.name == "carol");
    }

    #[test]
    fn one_person_keeps_a_bounded_number_of_sessions_and_the_oldest_give_way() {
        let c = conn();
        for n in 0..(SESSIONS_PER_USER as i64 + 15) {
            store_session(&c, &hash_token(&format!("t{n}")), "u2", "bob", false, 1000 + n, None, None).unwrap();
        }
        store_session(&c, &hash_token("alice"), "u1", "alice", true, 5000, None, None).unwrap();
        let bob: i64 = c.query_row("SELECT COUNT(*) FROM sessions WHERE user_id = 'u2'", [], |r| r.get(0)).unwrap();
        assert_eq!(bob, SESSIONS_PER_USER as i64, "one person's sign-ins are not bounded");
        let newest = SESSIONS_PER_USER as i64 + 14;
        assert!(resolve_session_in(&c, &open(), &format!("t{newest}"), 2000, Some(true)).unwrap().is_some(), "the newest was dropped");
        assert!(resolve_session_in(&c, &open(), "t0", 2000, Some(true)).unwrap().is_none(), "the oldest is still open");
        assert!(resolve_session_in(&c, &open(), "alice", 6000, Some(true)).unwrap().is_some(), "somebody else's session gave way");
    }

    /// A sign-in loop fits dozens of sessions into one second, and `created_at` is whole seconds: which of
    /// them gave way was decided by the token's hash, so the oldest could outlive the limit.
    #[test]
    fn within_one_second_it_is_still_the_oldest_session_that_gives_way() {
        let c = conn();
        for n in 0..(SESSIONS_PER_USER + 20) {
            store_session(&c, &hash_token(&format!("s{n}")), "u2", "bob", false, 1000, None, None).unwrap();
        }
        let open_now = |t: &str| resolve_session_in(&c, &open(), t, 1000, Some(true)).unwrap().is_some();
        let kept: Vec<usize> = (0..SESSIONS_PER_USER + 20).filter(|n| open_now(&format!("s{n}"))).collect();
        assert_eq!(kept, (20..SESSIONS_PER_USER + 20).collect::<Vec<_>>(), "the newest thirty, in the order they were made");
    }

    #[test]
    fn signing_in_writes_down_what_jellyfin_just_said_about_them() {
        let c = conn();
        // A Jellystat import writes a row for somebody the users read has not reached yet, with the
        // file's word for whether they administer Jellyfin. The file is not Jellyfin.
        c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u3', 'dave', 1, 0);").unwrap();
        remember_sign_in(&c, "u3", "dave", false, &every_library(), true, 1000).unwrap();
        c.execute("INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES (?1, 'u3', 'dave', 0, 1, 9999999999)", [hash_token("dave-cookie")]).unwrap();
        assert!(!resolve_session_in(&c, &open(), "dave-cookie", 1000, Some(true)).unwrap().unwrap().is_admin, "an imported row crowned somebody Jellyfin did not");
        // Jellyfin has just let them in, so they are there and not disabled, whatever the last read said.
        c.execute_batch("UPDATE users SET removed = 1, is_disabled = 1 WHERE id = 'u2'").unwrap();
        remember_sign_in(&c, "u2", "bob", false, &every_library(), true, 1000).unwrap();
        let bob: (i64, i64, i64) = c.query_row("SELECT is_admin, is_disabled, removed FROM users WHERE id = 'u2'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(bob, (0, 0, 0));
        // And somebody the read has never seen gets a row of their own.
        remember_sign_in(&c, "u9", "carol", true, &every_library(), true, 1000).unwrap();
        let carol: (String, i64) = c.query_row("SELECT name, is_admin FROM users WHERE id = 'u9'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(carol, ("carol".to_string(), 1));
        // What of the library Jellyfin lets them see comes with them, so somebody new is not shut out until the users read.
        let films = crate::access::policy(&json!({ "Policy": { "EnableAllFolders": false, "EnabledFolders": ["films"] } }));
        remember_sign_in(&c, "u8", "erin", false, &films, true, 1000).unwrap();
        let erin = crate::access::Access::of(&c, "u8", false).unwrap();
        assert!(erin.may_see_library("1:films") && !erin.may_see_library("1:adult"));
    }

    /// Somebody disabled in Jellyfin while their sign-in is under way: the users read that says so came after Jellyfin
    /// answered the sign-in, and the sign-in's older word put them back, their other sessions and keys with them.
    #[test]
    fn a_sign_in_does_not_undo_what_a_later_users_read_said() {
        let mut c = conn();
        let disabled = [json!({ "Id": "u2", "Name": "bob", "Policy": { "IsAdministrator": false, "IsDisabled": true } })];
        crate::sync::store_users(&mut c, &disabled, true, 1001).unwrap();
        remember_sign_in(&c, "1:u2", "bob", true, &every_library(), true, 1000).unwrap();
        let bob: (i64, i64) = c.query_row("SELECT is_admin, is_disabled FROM users WHERE id = '1:u2'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(bob, (0, 1));
        remember_sign_in(&c, "1:u2", "bob", false, &every_library(), true, 1002).unwrap();
        assert_eq!(c.query_row("SELECT is_disabled FROM users WHERE id = '1:u2'", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "let in by Jellyfin after that read");
    }

    fn every_library() -> crate::access::Policy {
        crate::access::policy(&json!({ "Policy": { "EnableAllFolders": true } }))
    }

    /// What somebody holds now, read in one place for a session, a key, a sign-in and the look at a name before it: an
    /// administrator holds everything and has no row to read, anybody else their own grants and the defaults, and nothing
    /// at all (`None`) when they may not sign in.
    #[test]
    fn what_somebody_holds_now_is_read_in_one_place() {
        let c = conn();
        let closed = Settings::default();
        assert_eq!(perms_now(&c, "u1", true, &closed).unwrap(), Some(Perms::ALL));
        assert_eq!(perms_now(&c, "u2", false, &closed).unwrap(), None, "bob holds see_everyone, which is no invitation");
        assert_eq!(perms_now(&c, "u2", false, &open()).unwrap(), Some(Perms { see_everyone: true, ..Perms::default() }));
        assert_eq!(perms_now(&c, "nobody", false, &open()).unwrap(), Some(Perms::default()), "no row: the defaults alone");
        // An administrator's row, should one be left from before they were one, is not what they hold.
        c.execute_batch("INSERT INTO user_permissions(user_id, permissions, updated_at) VALUES ('u1', '[]', 1)").unwrap();
        assert_eq!(perms_now(&c, "u1", true, &closed).unwrap(), Some(Perms::ALL));
    }

    #[test]
    fn an_expired_revoked_or_unknown_key_is_refused() {
        let c = conn();
        let (id, expiring) = whole_key(&c, "u2");
        c.execute("UPDATE api_keys SET expires_at = 2000 WHERE id = ?1", [id]).unwrap();
        assert!(me(&c, &open(), &expiring, 1999).is_ok());
        assert!(me(&c, &open(), &expiring, 2000).is_err(), "expired on the second");
        let (rid, revoked) = whole_key(&c, "u2");
        c.execute("UPDATE api_keys SET revoked_at = 1500 WHERE id = ?1", [rid]).unwrap();
        assert!(me(&c, &open(), &revoked, 1600).is_err());
        assert!(me(&c, &open(), &format!("fs_{}", "0".repeat(64)), 1000).is_err(), "unknown");
        assert!(me(&c, &open(), "not a key", 1000).is_err(), "not even shaped like one");
        assert_ne!(id, rid);
    }

    #[test]
    fn a_key_of_someone_who_may_no_longer_sign_in_is_refused() {
        let c = conn();
        let (_, key) = whole_key(&c, "u2");
        assert!(me(&c, &open(), &key, 1000).is_ok());
        let closed = Settings { allow_user_login: false, ..Default::default() };
        assert!(me(&c, &closed, &key, 1000).is_err(), "sign-in switched off, no sign_in grant: the key dies with the access");
        c.execute_batch("UPDATE user_permissions SET permissions = '[\"sign_in\"]' WHERE user_id = 'u2'").unwrap();
        assert!(me(&c, &closed, &key, 1000).is_ok(), "granted sign_in, the key lives");
        c.execute_batch("UPDATE users SET is_disabled = 1 WHERE id = 'u2'").unwrap();
        assert!(me(&c, &open(), &key, 1000).is_err(), "disabled in Jellyfin");
        c.execute_batch("UPDATE users SET is_disabled = 0, removed = 1 WHERE id = 'u2'").unwrap();
        assert!(me(&c, &open(), &key, 1000).is_err(), "removed from Jellyfin");
    }

    /// A host on a sibling name may set a cookie for the whole domain, sent first: a victim then worked inside the
    /// attacker's account, adding their webhooks and keys to it. On https the session is a `__Host-` cookie, which only
    /// this host can set, and it wins; two cookies of the plain name are one too many to choose between.
    #[test]
    fn a_cookie_another_host_could_have_set_does_not_win() {
        let with = |cookies: &'static str| {
            let mut h = HeaderMap::new();
            h.insert(COOKIE, HeaderValue::from_static(cookies));
            cookie_token(&h, false)
        };
        assert_eq!(with("finstats_session=tossed; __Host-finstats_session=mine").as_deref(), Some("mine"));
        assert_eq!(with("finstats_session=tossed; finstats_session=mine"), None);
        assert_eq!(with("finstats_session=mine").as_deref(), Some("mine"), "plain http, and sessions from before");
        // A session begun on https says so in its token, and is never taken under the plain name: before the browser holds
        // a `__Host-` cookie (or once it signed out), a sibling's tossed cookie was the only one sent, and won.
        assert_eq!(with("finstats_session=h0123abcd"), None, "an https session under the plain name");
        assert_eq!(with("__Host-finstats_session=h0123abcd").as_deref(), Some("h0123abcd"));
        assert_eq!(with("finstats_session=p0123abcd").as_deref(), Some("p0123abcd"), "a session begun on http");
        let set = session_cookie("t", 60, true);
        assert!(set.to_str().unwrap().starts_with("__Host-finstats_session=t; Path=/;") && set.to_str().unwrap().contains("Secure"));
        assert!(session_cookie("t", 60, false).to_str().unwrap().starts_with("finstats_session=t;"));
    }

    #[test]
    fn the_header_beats_the_cookie() {
        let mut h = HeaderMap::new();
        h.insert(COOKIE, HeaderValue::from_static("finstats_session=cookie-token"));
        assert_eq!(pick_credential(&h, false).unwrap(), Presented::Cookie("cookie-token".into()));
        h.insert(AUTHORIZATION, HeaderValue::from_static("Bearer fs_abc"));
        assert_eq!(pick_credential(&h, false).unwrap(), Presented::Bearer("fs_abc".into()), "an explicit header, not the ambient cookie");
        h.insert(AUTHORIZATION, HeaderValue::from_static("Bearer"));
        assert_eq!(pick_credential(&h, false).unwrap_err().0, StatusCode::UNAUTHORIZED, "a key sent wrong never falls back to the cookie");
        // A proxy's own sign-in (nginx's auth_basic) passes `Authorization: Basic` along with every request: that is not
        // FinStats' to judge, and the cookie beside it is the browser's.
        h.insert(AUTHORIZATION, HeaderValue::from_static("Basic dXNlcjpwYXNz"));
        assert_eq!(pick_credential(&h, false).unwrap(), Presented::Cookie("cookie-token".into()));
        let mut basic_alone = HeaderMap::new();
        basic_alone.insert(AUTHORIZATION, HeaderValue::from_static("Basic dXNlcjpwYXNz"));
        assert_eq!(pick_credential(&basic_alone, false).unwrap_err().0, StatusCode::UNAUTHORIZED);
        assert_eq!(pick_credential(&HeaderMap::new(), false).unwrap_err().0, StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn only_a_token_shaped_like_a_key_reaches_the_database() {
        let hex64 = "a".repeat(64);
        assert!(looks_like_key(&format!("fs_{hex64}")));
        assert!(!looks_like_key(&format!("fs_{}", "a".repeat(63))));
        assert!(!looks_like_key(&format!("fs_{}", "A".repeat(64))), "lowercase hex only");
        assert!(!looks_like_key(&hex64), "no prefix");
        assert!(!looks_like_key(&format!("fs_{}", "g".repeat(64))));
        assert!(!looks_like_key(""));
    }

    /// Before Jellyfin is asked, the name typed must be somebody who may use FinStats: Jellyfin counts every failure
    /// against the account (and locks it), judges "remote access" on FinStats' own address, and logs FinStats as the one
    /// guessing. Until the users have been read once, nobody is known, so everybody is asked about as before.
    #[test]
    fn only_a_name_that_may_use_finstats_is_put_to_jellyfin() {
        let c = conn();
        let closed = Settings::default();
        assert_eq!(may_try(&c, &closed, "nobody").unwrap(), None, "no users read yet: Jellyfin decides, as for the wizard's first sign-in");
        c.execute_batch("INSERT INTO task_runs(task, state, started_at, finished_at) VALUES ('sync_users', 'ok', 1, 2)").unwrap();
        assert_eq!(may_try(&c, &closed, "nobody").unwrap(), Some(false), "a name that is nobody");
        assert_eq!(may_try(&c, &closed, "ALICE").unwrap(), Some(true), "an administrator, however the name is typed");
        assert_eq!(may_try(&c, &closed, "bob").unwrap(), Some(false), "not allowed in");
        assert_eq!(may_try(&c, &open(), "bob").unwrap(), Some(true), "sign-in open to everybody");
        c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u7', 'Åse', 1, 1)").unwrap();
        assert_eq!(may_try(&c, &closed, "åse").unwrap(), Some(true), "a letter past ASCII, typed in the other case, as Jellyfin takes it");
        c.execute_batch("UPDATE users SET is_disabled = 1 WHERE id = 'u1'").unwrap();
        assert_eq!(may_try(&c, &closed, "alice").unwrap(), Some(false), "disabled in Jellyfin");
        c.execute_batch("UPDATE users SET is_disabled = 0, removed = 1 WHERE id = 'u1'").unwrap();
        assert_eq!(may_try(&c, &closed, "alice").unwrap(), Some(false), "gone from Jellyfin");
    }

    /// Once the users have been read, they stay known: a later read that failed, or the minute before a finished read is
    /// written to the task list, put every name to Jellyfin again.
    #[test]
    fn once_the_users_are_read_a_failed_read_puts_no_name_to_jellyfin() {
        let mut c = crate::db::test_conn();
        let closed = Settings::default();
        let users = vec![json!({ "Id": "u1", "Name": "alice", "Policy": { "IsAdministrator": true, "IsDisabled": false } })];
        crate::sync::store_users(&mut c, &users, false, 1).unwrap();
        assert_eq!(may_try(&c, &closed, "mallory").unwrap(), Some(false), "read, though no finished run is written yet");
        c.execute_batch("INSERT INTO task_runs(task, state, started_at, finished_at) VALUES ('sync_users', 'error', 3, 4)").unwrap();
        assert_eq!(may_try(&c, &closed, "mallory").unwrap(), Some(false), "the last read failed");
        assert_eq!(may_try(&c, &closed, "alice").unwrap(), Some(true));
    }

    /// Every refusal is answered no sooner than one deadline counted from when the request began, whether FinStats or
    /// Jellyfin turned the name down: a name refused here waited the typical time after its own lookups, a forwarded one
    /// answered at Jellyfin's own speed, and the difference told which names were somebody.
    ///
    /// The deadline is arithmetic and is held as that; what is left to the clock is a wait that is never too short, and an
    /// order (who is answered first), neither of which a slow machine can fail.
    #[tokio::test]
    async fn every_refusal_is_answered_at_one_deadline_from_the_start() {
        let ms = std::time::Duration::from_millis;
        let (typical, began) = (ms(100), tokio::time::Instant::now());
        assert_eq!(refusal_deadline(began, typical, REFUSAL_JITTER.start), began + ms(105), "from the start, and a little more than typical");
        assert_eq!(refusal_deadline(began, typical, REFUSAL_JITTER.end), began + ms(135));
        assert_eq!(refusal_deadline(began - ms(250), typical, REFUSAL_JITTER.end), began - ms(115), "already late: nothing is added for the time spent");
        for already in [ms(1), ms(90)] {
            let began = tokio::time::Instant::now();
            tokio::time::sleep(already).await;
            // Counted from now it would be answered 195 ms in at the soonest, and the timer would be first.
            tokio::select! {
                biased;
                _ = refuse_no_sooner(began, typical) => {}
                _ = tokio::time::sleep_until(began + ms(160)) => panic!("{already:?} in, the wait began again from there"),
            }
            assert!(began.elapsed() >= typical, "{already:?} in, answered after {:?}: sooner than Jellyfin ever is means nobody", began.elapsed());
        }
        // A refusal already late waits no longer: it is answered before a timer begun now for half the typical time.
        tokio::select! {
            biased;
            _ = refuse_no_sooner(tokio::time::Instant::now() - ms(250), typical) => {}
            _ = tokio::time::sleep(typical / 2) => panic!("a refusal already late waited again"),
        }
    }

    /// A name refused without asking Jellyfin waits about as long as one Jellyfin turned down, or how fast the answer came
    /// would tell which names are somebody.
    #[test]
    fn a_refusal_takes_about_as_long_as_jellyfin_takes_to_refuse() {
        let mut took = FailureTime::default();
        assert_eq!(took.typical(), FailureTime::FIRST_GUESS);
        for _ in 0..50 {
            took.saw(std::time::Duration::from_millis(900));
        }
        let t = took.typical().as_millis();
        assert!((850..=950).contains(&t), "{t}");
        // Not about as long on average: a refusal sooner than Jellyfin's slower ones would still be nobody's.
        took.saw(std::time::Duration::from_millis(1400));
        took.saw(std::time::Duration::from_millis(900));
        assert!(took.typical() >= std::time::Duration::from_millis(1300), "{:?}", took.typical());
        took.saw(std::time::Duration::from_secs(60));
        assert!(took.typical() <= FailureTime::LONGEST, "one slow answer does not hold every refusal for a minute");
    }

    #[test]
    fn a_key_is_touched_at_most_once_a_minute() {
        assert!(touch_due(None, 1000));
        assert!(!touch_due(Some(1000 - 30), 1000));
        assert!(touch_due(Some(1000 - 61), 1000));
    }

    /// A burst of first requests with a new key all read it as never used, before any of them has written its use down:
    /// each wrote a first use, and "its first use is an audit entry" was as many entries as there were requests. The same
    /// burst at a minute's end is one write now.
    #[test]
    fn a_burst_of_first_requests_is_one_first_use() {
        let c = conn();
        let (id, _) = key_for(&c, "u2", &["activity:read"], false);
        let by = |ip: &str| Actor { user_id: Some("u2".into()), user_name: Some("bob".into()), ip: ip.parse().ok(), key_id: Some(id) };
        let first_uses = || c.query_row("SELECT COUNT(*) FROM audit WHERE kind = 'key_used' AND key_id = ?1", [id], |r| r.get::<_, i64>(0)).unwrap();
        let last = || c.query_row("SELECT last_used_at, last_used_ip FROM api_keys WHERE id = ?1", [id], |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<String>>(1)?))).unwrap();
        // Both read `last_used_at` as empty.
        touch_key(&c, id, None, by("192.168.1.10"), 2000).unwrap();
        touch_key(&c, id, None, by("192.168.1.11"), 2000).unwrap();
        assert_eq!(first_uses(), 1);
        assert_eq!(last(), (Some(2000), Some("192.168.1.10".into())), "the one that wrote it");
        // A minute on, two that both read the same last use: one writes, and neither is a first use.
        touch_key(&c, id, Some(2000), by("192.168.1.12"), 2060).unwrap();
        touch_key(&c, id, Some(2000), by("192.168.1.13"), 2061).unwrap();
        assert_eq!((last(), first_uses()), ((Some(2060), Some("192.168.1.12".into())), 1));
    }

    #[test]
    fn a_token_is_stored_only_as_a_hash() {
        let c = conn();
        let (_, key) = whole_key(&c, "u2");
        assert!(looks_like_key(&key));
        let plain: i64 = c.query_row("SELECT COUNT(*) FROM api_keys WHERE token_hash = ?1", [&key], |r| r.get(0)).unwrap();
        let hashed: i64 = c.query_row("SELECT COUNT(*) FROM api_keys WHERE token_hash = ?1", [hash_token(&key)], |r| r.get(0)).unwrap();
        assert_eq!((plain, hashed), (0, 1));
    }

    #[test]
    fn bearer_scheme_is_case_insensitive_and_spacing_tolerant() {
        let h = |v: &'static str| { let mut m = HeaderMap::new(); m.insert(AUTHORIZATION, HeaderValue::from_static(v)); m };
        assert_eq!(bearer_token(&h("bearer x")).unwrap().unwrap(), "x");
        assert_eq!(bearer_token(&h("BEARER   x  ")).unwrap().unwrap(), "x");
        assert!(bearer_token(&h("Basic x")).unwrap().is_err());
        assert!(bearer_token(&h("Bearer")).unwrap().is_err());
        assert!(bearer_token(&h("Bearer   ")).unwrap().is_err());
        assert!(bearer_token(&HeaderMap::new()).is_none(), "no header at all is not an error: the cookie may be there");
    }
}

#[cfg(test)]
mod me_tests {
    use super::*;

    #[tokio::test]
    async fn me_says_where_a_title_opens_in_jellyfin() {
        let app = crate::state::test_app();
        let me = || user_json(&app, "u1", "alice", false, false, Perms::default());
        assert_eq!(me().await["jellyfin_details"], Value::Null, "no Jellyfin yet, no link");
        // The address FinStats reads Jellyfin at is often one inside the house, which only administrators are shown; a
        // link is offered once Settings names the address people open Jellyfin at.
        *app.config.write().unwrap() = Some(JfConfig { url: "http://192.168.1.10:8096".into(), api_key: "k".into(), server_name: "Jellyfin".into(), server_version: String::new(), from_env: false });
        assert_eq!(me().await["jellyfin_details"], Value::Null, "the internal address was told to everyone signed in");
        // An administrator is shown that address anyway (the outbound list does), so their menu still opens Jellyfin.
        assert_eq!(user_json(&app, "u0", "olivia", true, true, Perms::ALL).await["jellyfin_details"], json!("http://192.168.1.10:8096/web/#/details?id="));
        app.update_settings(|s| {
            s.jellyfin_public_url = "https://jellyfin.example.com/".into();
            Ok(())
        })
        .await
        .unwrap();
        // The page of a title is this followed by its id: one rule for the link, `jellyfin::web_link`'s.
        assert_eq!(me().await["jellyfin_details"], json!(crate::jellyfin::web_link("https://jellyfin.example.com/", "")));
        assert_eq!(me().await["jellyfin_details"], json!("https://jellyfin.example.com/web/#/details?id="));
    }

    /// How many streams `/now-playing` will show them, so the page draws that many placeholders and not one too many:
    /// their own without seeing everybody, and nothing through a key that may not ask who is playing.
    #[tokio::test]
    async fn me_says_how_many_streams_now_playing_will_show() {
        use crate::grants::{Grants, KeyGrant};
        let app = crate::state::test_app();
        let playing = |user: AuthUser| async { me(State(app.clone()), user).await.unwrap().0["user"]["now_playing"].clone() };
        let alice = |everyone: bool, credential| AuthUser { id: "1:u1".into(), name: "alice".into(), is_admin: false, perms: Perms { see_everyone: everyone, ..Perms::default() }, credential, ip: None };
        let key = |name: &str| Credential::Key { id: 1, grant: KeyGrant { can: Grants::parse([name]).unwrap(), everyone: true } };
        assert_eq!(playing(alice(true, Credential::Session)).await, json!(0));
        *app.live.write().unwrap() = vec![json!({ "user_id": "1:u1" }), json!({ "user_id": "1:u2" }), json!({ "user_id": "1:u2" })];
        assert_eq!(playing(alice(true, Credential::Session)).await, json!(3));
        assert_eq!(playing(alice(false, Credential::Session)).await, json!(1), "how many others play is not theirs to know");
        assert_eq!(playing(alice(true, key("now_playing:read"))).await, json!(3));
        assert_eq!(playing(alice(true, key("statistics:read"))).await, Value::Null, "a key that may not ask who is playing");
    }

    /// The day their history begins on, so a page can offer the days there are: their own without seeing everybody, nothing
    /// while there is none, and nothing through a key that may read no plays.
    #[tokio::test]
    async fn me_says_the_day_the_history_begins() {
        use crate::grants::{Grants, KeyGrant};
        let app = crate::state::test_app();
        let first = |user: AuthUser| async { me(State(app.clone()), user).await.unwrap().0["user"]["first_day"].clone() };
        let alice = |everyone: bool, credential| AuthUser { id: "1:u1".into(), name: "alice".into(), is_admin: false, perms: Perms { see_everyone: everyone, ..Perms::default() }, credential, ip: None };
        let key = |name: &str| Credential::Key { id: 1, grant: KeyGrant { can: Grants::parse([name]).unwrap(), everyone: true } };
        assert_eq!(first(alice(true, Credential::Session)).await, Value::Null, "nothing played yet");
        app.db.call(|c| {
            c.execute_batch("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, deleted_at) VALUES
                ('live', '1:u2', 'bob', 'i1', 'Sintel', 'Movie', strftime('%s', '2024-03-01 12:00:00', 'utc'), strftime('%s', '2024-03-01 13:00:00', 'utc'), 3600, 1),
                ('live', '1:u2', 'bob', 'i1', 'Sintel', 'Movie', strftime('%s', '2025-03-01 12:00:00', 'utc'), strftime('%s', '2025-03-01 13:00:00', 'utc'), 3600, NULL),
                ('live', '1:u1', 'alice', 'i1', 'Sintel', 'Movie', strftime('%s', '2026-05-07 12:00:00', 'utc'), strftime('%s', '2026-05-07 13:00:00', 'utc'), 3600, NULL);")?;
            Ok(())
        }).await.unwrap();
        assert_eq!(first(alice(true, Credential::Session)).await, json!("2025-03-01"), "the first that is not in the trash");
        assert_eq!(first(alice(false, Credential::Session)).await, json!("2026-05-07"), "when others began is not theirs to know");
        assert_eq!(first(alice(true, key("statistics:read"))).await, json!("2025-03-01"));
        assert_eq!(first(alice(true, key("now_playing:read"))).await, Value::Null, "a key that may read no plays");
    }

    /// Everybody signed in is told the address FinStats is reached at, so a calendar feed's link is made with it. It was
    /// read from the settings, which only a manager may read: anybody else got a 403 and a link that works only at home.
    #[tokio::test]
    async fn me_says_the_address_finstats_is_reached_at() {
        let app = crate::state::test_app();
        let me = || user_json(&app, "u1", "alice", false, false, Perms::default());
        assert_eq!(me().await["public_url"], Value::Null, "none set, none said");
        app.update_settings(|s| {
            s.public_url = "https://stats.example.com/".into();
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(me().await["public_url"], json!("https://stats.example.com"), "without the slash a path is put after");
    }
}
