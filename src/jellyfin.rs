//! Minimal Jellyfin API client: only the endpoints FinStats needs.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use crate::i18n;

pub const APP_NAME: &str = "finstats";
/// The kinds of item FinStats keeps from a library: what can be played, and what holds what can be played.
pub const ITEM_TYPES: &str = "Movie,Series,Season,Episode,Audio,MusicAlbum,MusicVideo,Video,Book,AudioBook";

#[derive(Clone)]
pub struct Jellyfin {
    http: Client,
    base: String,
    token: Option<String>,
    device_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PublicInfo {
    pub server_name: Option<String>,
    pub version: Option<String>,
    pub id: Option<String>,
}

// No `Debug`: it holds the access token of a Jellyfin session, and nothing should be able to print it by accident.
pub struct AuthResult {
    pub user_id: String,
    pub user_name: String,
    pub is_admin: bool,
    /// What of the library Jellyfin lets them see.
    pub policy: crate::access::Policy,
    /// Whether Jellyfin lets them in from outside the home network ([`remote_access`]).
    pub remote_access: bool,
    pub access_token: String,
}

/// Jellyfin's "allow remote connections" for a user, on by default as in Jellyfin.
pub fn remote_access(user: &Value) -> bool {
    user["Policy"]["EnableRemoteAccess"].as_bool().unwrap_or(true)
}

/// Who an answer to a sign-in says has signed in; nobody when it names no user. `typed` is the name to go by when it has none.
fn signed_in_as(v: &Value, typed: &str) -> Option<AuthResult> {
    let user = &v["User"];
    Some(AuthResult {
        user_id: user["Id"].as_str().map(crate::ids::from_first).filter(|id| !id.is_empty())?,
        user_name: user["Name"].as_str().unwrap_or(typed).to_string(),
        is_admin: user["Policy"]["IsAdministrator"].as_bool().unwrap_or(false),
        policy: crate::access::policy(user),
        remote_access: remote_access(user),
        access_token: v["AccessToken"].as_str().unwrap_or_default().to_string(),
    })
}

#[derive(Debug)]
pub enum AuthError {
    InvalidCredentials,
    Other(anyhow::Error),
}

/// A Quick Connect code, and the secret that is asked about and traded for a sign-in. No `Debug`: the secret is as good
/// as the password of whoever approves the code.
pub struct QuickCode {
    pub secret: String,
    pub code: String,
}

/// Why Jellyfin did not answer a Quick Connect question with what was asked. `Other` never holds the secret.
#[derive(Debug)]
pub enum QuickError {
    /// Switched off in Jellyfin.
    Off,
    /// Jellyfin no longer knows the code: ten minutes have passed, or it was started again.
    Gone,
    Other(String),
}

/// Quick Connect is asked while somebody waits at the sign-in page.
const QUICK_WITHIN: Duration = Duration::from_secs(10);
/// Its small answers: whether it is on, a code, whether it is approved.
const QUICK: Limits = Limits { bytes: 64 << 10, items: usize::MAX, nodes: 1_000 };

/// Jellyfin 10.x answers in PascalCase by default, newer servers in camelCase.
/// Asking for the profile explicitly gets the same shape from both.
const ACCEPT_PASCAL: &str = r#"application/json; profile="PascalCase""#;

pub fn http_client() -> Client {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(reqwest::header::ACCEPT, reqwest::header::HeaderValue::from_static(ACCEPT_PASCAL));
    crate::services::use_ring();
    Client::builder()
        .default_headers(headers)
        .tls_certs_merge(crate::services::built_in_roots())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(60))
        .pool_max_idle_per_host(2)
        .user_agent(concat!("finstats/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("building http client")
}

/// Accepts what people actually type: missing scheme, trailing slash, a pasted `/web/` path.
pub fn normalize_url(input: &str) -> Result<String> {
    normalize(input, || i18n::t("server.jellyfin.enter_address", &[]))
}

/// The same forgiving reading for any service a person types the address of.
pub fn normalize_url_of(input: &str, what: &str) -> Result<String> {
    normalize(input, || i18n::t("server.jellyfin.enter_address_of", &[("what", what.into())]))
}

/// `input` read forgivingly; `empty` says what to type when nothing was.
fn normalize(input: &str, empty: impl FnOnce() -> String) -> Result<String> {
    let mut s = input.trim().to_string();
    if s.is_empty() {
        bail!(empty());
    }
    if !s.starts_with("http://") && !s.starts_with("https://") {
        s = format!("http://{s}");
    }
    // Only in the path: the "//" after the scheme would find a host called "web" otherwise.
    let path_at = s.find("://").map_or(0, |i| i + 3);
    let path_at = s[path_at..].find('/').map_or(s.len(), |i| path_at + i);
    if let Some(i) = s[path_at..].find("/web").map(|i| path_at + i)
        && (s[i..].starts_with("/web/") || s.ends_with("/web"))
    {
        s.truncate(i);
    }
    while s.ends_with('/') {
        s.pop();
    }
    reqwest::Url::parse(&s).map_err(|_| anyhow!(i18n::t("server.jellyfin.invalid_url", &[])))?;
    Ok(s)
}

/// `http://box:8096` → `ws://box:8096/socket`, `https://media.example/jf` → `wss://media.example/jf/socket`.
/// A base behind a reverse proxy keeps its path, which is why this is a swap on the already-normalised
/// string and not `Url::set_scheme` (which refuses http → ws).
pub fn socket_url_of(base: &str) -> Result<String> {
    let base = base.trim_end_matches('/');
    let ws = match base.split_once("://") {
        Some(("http", rest)) => format!("ws://{rest}"),
        Some(("https", rest)) => format!("wss://{rest}"),
        _ => bail!("{base} is not an http address"),
    };
    Ok(format!("{ws}/socket"))
}

/// Percent-encoding for the one query fallback below: everything but the unreserved set.
pub(crate) fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The most one of Jellyfin's JSON answers may be, unpacked: a page of the library is a few megabytes.
const JSON_MAX: usize = 256 << 20;
/// The most a picture may be.
const IMAGE_MAX: usize = 20 << 20;
/// A theme song longer than this is not one: they are a show's opening or a film's theme, a few megabytes at most.
const THEME_MAX: usize = 24 << 20;

use crate::services::Limits;

/// What any of Jellyfin's answers may hold. Bytes alone bound nothing: `{}` is two bytes and a value of its own, so a
/// little gzip under the byte cap was millions of values and gigabytes of memory. No list is cut short (`items`): a
/// list read in part would be taken for the whole; an answer past its values is refused instead.
const READ: Limits = Limits { bytes: JSON_MAX, items: usize::MAX, nodes: 2_000_000 };
/// The sessions, read every few seconds, whether asked for or pushed: a few kilobytes a person of what is kept. The bytes
/// allow for the queues read past (`QUEUES`); the values are what forty people watching the largest files at once hold.
pub(crate) const SESSIONS: Limits = Limits { bytes: 64 << 20, items: usize::MAX, nodes: 400_000 };
/// What a session carries that nobody here reads, and that its player decides the size of: everything it has queued, by id
/// and, up to Jellyfin 10.11, each title in full. One long queue was larger than all sessions may be, and while it lasted
/// nobody's plays were recorded.
const QUEUES: &[&str] = &["NowPlayingQueue", "NowPlayingQueueFullItems"];

/// A list of sessions, or a message with one in it, within `SESSIONS`.
pub(crate) fn parse_sessions(bytes: &[u8]) -> serde_json::Result<Value> {
    crate::services::parse_past(bytes, SESSIONS, QUEUES)
}
/// The values one item of a page may hold on average, each key counted: a film in two versions of forty streams each,
/// with a hundred people, holds about 7,500, and an episode a tenth of that.
const PER_ITEM: usize = 10_000;

/// A page of `limit` items, paid for by the items it asked for.
fn page_of(limit: usize) -> Limits {
    Limits { nodes: limit.saturating_mul(PER_ITEM).saturating_add(10_000), ..READ }
}

/// An answer's JSON, read no further than `limits` allow (`services::body_at_most`, `services::parse_within`), and
/// parsed off the threads that serve requests.
async fn json_of<T: serde::de::DeserializeOwned>(resp: reqwest::Response, limits: Limits) -> Result<T> {
    let body = crate::services::body_at_most(resp, limits.bytes).await?.ok_or_else(|| anyhow!("the answer is larger than {} MB", limits.bytes >> 20))?;
    let value = tokio::task::spawn_blocking(move || crate::services::parse_within(&body, limits)).await??;
    Ok(serde_json::from_value(value)?)
}

impl Jellyfin {
    pub fn new(http: Client, base: &str, token: Option<String>, device_id: &str) -> Self {
        Self { http, base: base.trim_end_matches('/').to_string(), token, device_id: device_id.to_string() }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    fn auth_header(&self, token: Option<&str>) -> String {
        let mut h = format!(
            r#"MediaBrowser Client="{APP_NAME}", Device="{APP_NAME}", DeviceId="{}", Version="{}""#,
            self.device_id,
            env!("CARGO_PKG_VERSION")
        );
        if let Some(t) = token {
            h.push_str(&format!(r#", Token="{t}""#));
        }
        h
    }

    /// What `socket.rs` needs to open `/socket`: the URL and the same `Authorization` every read carries.
    /// The header, not `?ApiKey=`, so the key stays out of proxy logs and out of any message naming the URL.
    pub fn socket_handshake(&self) -> Result<(String, String)> {
        Ok((socket_url_of(&self.base)?, self.auth_header(self.token.as_deref())))
    }

    /// The same URL with the key in the query, for the one server that refuses the header on an upgrade.
    /// Never logged, never stored: it is built at the moment of the retry and dropped with it. `ApiKey`, not the older
    /// `api_key`: Jellyfin 12 answers that one 401 unless its legacy authorization is switched back on.
    pub fn socket_url_with_key(&self) -> Result<String> {
        let url = socket_url_of(&self.base)?;
        Ok(match self.token.as_deref() {
            Some(t) => format!("{url}?ApiKey={}&deviceId={}", urlencode(t), urlencode(&self.device_id)),
            None => url,
        })
    }

    fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.http.get(format!("{}{}", self.base, path)).header("Authorization", self.auth_header(self.token.as_deref()))
    }

    async fn get_json(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        self.get_json_within(path, query, READ).await
    }

    async fn get_json_within(&self, path: &str, query: &[(&str, String)], limits: Limits) -> Result<Value> {
        let resp = self.get(path).query(query).send().await.with_context(|| format!("GET {path}"))?;
        let status = resp.status();
        if !status.is_success() {
            bail!(i18n::t("server.jellyfin.answered_for", &[("status", status.to_string().into()), ("path", path.into())]));
        }
        json_of(resp, limits).await.with_context(|| format!("decoding {path}"))
    }

    pub async fn public_info(&self) -> Result<PublicInfo> {
        let resp = self
            .http
            .get(format!("{}/System/Info/Public", self.base))
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    anyhow!(i18n::t("server.jellyfin.timed_out", &[("address", self.base.as_str().into())]))
                } else if e.is_connect() {
                    anyhow!(i18n::t("server.jellyfin.could_not_connect", &[("address", self.base.as_str().into())]))
                } else {
                    anyhow!(i18n::t("server.jellyfin.could_not_reach", &[("address", self.base.as_str().into()), ("error", e.to_string().into())]))
                }
            })?;
        if !resp.status().is_success() {
            bail!(i18n::t("server.jellyfin.not_jellyfin_status", &[("address", self.base.as_str().into()), ("status", resp.status().to_string().into())]));
        }
        let info: PublicInfo =
            json_of(resp, READ).await.map_err(|_| anyhow!(i18n::t("server.jellyfin.not_jellyfin", &[("address", self.base.as_str().into())])))?;
        if info.id.is_none() && info.version.is_none() {
            bail!(i18n::t("server.jellyfin.not_jellyfin", &[("address", self.base.as_str().into())]));
        }
        Ok(info)
    }

    pub async fn authenticate(&self, username: &str, password: &str) -> Result<AuthResult, AuthError> {
        let resp = self
            .http
            .post(format!("{}/Users/AuthenticateByName", self.base))
            .header("Authorization", self.auth_header(None))
            .json(&json!({ "Username": username, "Pw": password }))
            .send()
            .await
            .map_err(|e| AuthError::Other(anyhow!(i18n::t("server.jellyfin.unreachable", &[("error", e.to_string().into())]))))?;
        match resp.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(AuthError::InvalidCredentials),
            s if !s.is_success() => return Err(AuthError::Other(anyhow!(i18n::t("server.jellyfin.answered", &[("status", s.to_string().into())])))),
            _ => {}
        }
        let v: Value = json_of(resp, READ).await.map_err(AuthError::Other)?;
        signed_in_as(&v, username).ok_or_else(|| AuthError::Other(anyhow!("the answer names nobody")))
    }

    /// Whether this server offers Quick Connect.
    pub async fn quick_connect_enabled(&self) -> Result<bool, String> {
        match self.quick(self.http.get(format!("{}/QuickConnect/Enabled", self.base)), QUICK).await {
            Ok(v) => v.as_bool().ok_or_else(|| "the answer is neither yes nor no".into()),
            Err(QuickError::Other(e)) => Err(e),
            Err(QuickError::Off | QuickError::Gone) => Err("Jellyfin refused the question".into()),
        }
    }

    /// A new code for somebody to approve. Jellyfin signs in the device this client names itself as.
    pub async fn quick_connect_begin(&self) -> Result<QuickCode, QuickError> {
        let v = self.quick(self.http.post(format!("{}/QuickConnect/Initiate", self.base)), QUICK).await?;
        // What goes into an address and what a person reads: letters and digits, as every Jellyfin makes them.
        let plain = |key: &str, most: usize| v[key].as_str().filter(|s| (1..=most).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())).map(str::to_string);
        match (plain("Secret", 256), plain("Code", 16)) {
            (Some(secret), Some(code)) => Ok(QuickCode { secret, code }),
            _ => Err(QuickError::Other("the answer holds no code".into())),
        }
    }

    /// Whether somebody has approved the code this secret came with.
    pub async fn quick_connect_approved(&self, secret: &str) -> Result<bool, QuickError> {
        let v = self.quick(self.http.get(format!("{}/QuickConnect/Connect", self.base)).query(&[("secret", secret)]), QUICK).await?;
        Ok(v["Authenticated"].as_bool().unwrap_or(false))
    }

    /// Who approved it, as `authenticate` answers for a password.
    pub async fn authenticate_with_quick_connect(&self, secret: &str) -> Result<AuthResult, QuickError> {
        let v = self.quick(self.http.post(format!("{}/Users/AuthenticateWithQuickConnect", self.base)).json(&json!({ "Secret": secret })), READ).await?;
        signed_in_as(&v, "").ok_or_else(|| QuickError::Other("the answer names nobody".into()))
    }

    /// One Quick Connect question. An error says what went wrong and never where: the address of one holds the secret.
    async fn quick(&self, question: reqwest::RequestBuilder, limits: Limits) -> Result<Value, QuickError> {
        let other = |e: reqwest::Error| QuickError::Other(format!("{:#}", anyhow!(e.without_url())));
        let resp = question.header("Authorization", self.auth_header(None)).timeout(QUICK_WITHIN).send().await.map_err(other)?;
        match resp.status() {
            StatusCode::UNAUTHORIZED => Err(QuickError::Off),
            StatusCode::NOT_FOUND => Err(QuickError::Gone),
            s if !s.is_success() => Err(QuickError::Other(format!("Jellyfin answered {s}"))),
            _ => json_of(resp, limits).await.map_err(|e| match e.downcast::<reqwest::Error>() {
                Ok(e) => other(e),
                Err(e) => QuickError::Other(format!("{e:#}")),
            }),
        }
    }

    /// End the Jellyfin session created by `authenticate` so logins don't pile up as devices.
    pub async fn logout(&self, token: &str) {
        let _ = self
            .http
            .post(format!("{}/Sessions/Logout", self.base))
            .header("Authorization", self.auth_header(Some(token)))
            .send()
            .await;
    }

    /// Create (or reuse) an API key named after the app, using an admin's access token.
    pub async fn ensure_api_key(&self, admin_token: &str) -> Result<String> {
        let find = |v: &Value| -> Option<String> {
            v["Items"]
                .as_array()?
                .iter()
                .filter(|k| k["AppName"].as_str() == Some(APP_NAME))
                .filter_map(|k| k["AccessToken"].as_str())
                .next_back()
                .map(str::to_string)
        };
        let list = || async {
            let r = self
                .http
                .get(format!("{}/Auth/Keys", self.base))
                .header("Authorization", self.auth_header(Some(admin_token)))
                .send()
                .await?;
            if !r.status().is_success() {
                bail!(i18n::t("server.jellyfin.keys_list_refused", &[("status", r.status().to_string().into())]));
            }
            json_of::<Value>(r, READ).await
        };
        if let Some(k) = find(&list().await?) {
            return Ok(k);
        }
        let r = self
            .http
            .post(format!("{}/Auth/Keys", self.base))
            .query(&[("app", APP_NAME)])
            .header("Authorization", self.auth_header(Some(admin_token)))
            .send()
            .await?;
        if !r.status().is_success() {
            bail!(i18n::t("server.jellyfin.key_create_refused", &[("status", r.status().to_string().into())]));
        }
        find(&list().await?).ok_or_else(|| anyhow!(i18n::t("server.jellyfin.key_unreadable", &[])))
    }

    pub async fn system_info(&self) -> Result<Value> {
        self.get_json("/System/Info", &[]).await
    }

    pub async fn sessions(&self) -> Result<Vec<Value>> {
        let resp = self
            .get("/Sessions")
            .query(&[("ActiveWithinSeconds", "300")])
            .timeout(Duration::from_secs(15))
            .send()
            .await?;
        if !resp.status().is_success() {
            bail!(i18n::t("server.jellyfin.answered_for", &[("status", resp.status().to_string().into()), ("path", "/Sessions".into())]));
        }
        let body = crate::services::body_at_most(resp, SESSIONS.bytes).await?.ok_or_else(|| anyhow!("the answer is larger than {} MB", SESSIONS.bytes >> 20))?;
        match tokio::task::spawn_blocking(move || parse_sessions(&body)).await?? {
            Value::Array(list) => Ok(list),
            _ => bail!("unexpected /Sessions response"),
        }
    }

    pub async fn users(&self) -> Result<Vec<Value>> {
        match self.get_json("/Users", &[]).await? {
            Value::Array(a) => Ok(a),
            _ => bail!("unexpected /Users response"),
        }
    }

    pub async fn virtual_folders(&self) -> Result<Vec<Value>> {
        match self.get_json("/Library/VirtualFolders", &[]).await? {
            Value::Array(a) => Ok(a),
            _ => bail!("unexpected /Library/VirtualFolders response"),
        }
    }

    /// One page of what Jellyfin saved in a library since a moment (`changed_query`).
    pub async fn changed_page(&self, library_id: &str, since: i64, start: usize, limit: usize) -> Result<Vec<Value>> {
        let mut v = self.get_json_within("/Items", &changed_query(library_id, since, start, limit), page_of(limit)).await?;
        Ok(match v["Items"].take() {
            Value::Array(a) => a,
            _ => vec![],
        })
    }

    /// The ids of one page of what one person may see in a library (`visible_query`). An answer FinStats cannot read is
    /// an error, never an empty page: an empty list would hide everything, and a wrong one is worse.
    pub async fn visible_page(&self, library_id: &str, user_id: &str, start: usize, limit: usize) -> Result<Vec<String>> {
        let v = self.get_json_within("/Items", &visible_query(library_id, user_id, start, limit), page_of(limit)).await?;
        let Some(items) = v["Items"].as_array() else { bail!("unexpected /Items response") };
        Ok(items.iter().filter_map(|i| i["Id"].as_str()).map(crate::ids::from_first).collect())
    }

    /// One page of the people Jellyfin saved since a moment (`people_changed_query`).
    pub async fn changed_people_page(&self, since: i64, start: usize, limit: usize) -> Result<Vec<Value>> {
        let mut v = self.get_json_within("/Items", &people_changed_query(since, start, limit), page_of(limit)).await?;
        Ok(match v["Items"].take() {
            Value::Array(a) => a,
            _ => vec![],
        })
    }

    /// Every collection (box set) as `(id, name)`, as `user_id` (an administrator) sees them.
    pub async fn collections(&self, user_id: &str) -> Result<Vec<(String, String)>> {
        let q = [("userId", user_id.to_string()), ("Recursive", "true".into()), ("IncludeItemTypes", "BoxSet".into()), ("EnableImages", "false".into()), ("EnableUserData", "false".into())];
        let v = self.get_json("/Items", &q).await?;
        Ok(v["Items"].as_array().map(|a| a.iter().filter_map(|it| Some((it["Id"].as_str()?.to_string(), it["Name"].as_str().unwrap_or("").to_string()))).collect()).unwrap_or_default())
    }

    /// The ids of the titles in one collection, as `user_id` sees them: Jellyfin lists a box set's titles only for a person.
    pub async fn collection_items(&self, user_id: &str, collection_id: &str) -> Result<Vec<String>> {
        let q = [("userId", user_id.to_string()), ("ParentId", collection_id.to_string()), ("EnableImages", "false".into()), ("EnableUserData", "false".into())];
        let v = self.get_json("/Items", &q).await?;
        Ok(v["Items"].as_array().map(|a| a.iter().filter_map(|it| it["Id"].as_str().map(str::to_string)).collect()).unwrap_or_default())
    }

    /// One page of a library's items. Returns (items, total).
    pub async fn items_page(&self, library_id: &str, start: usize, limit: usize) -> Result<(Vec<Value>, usize)> {
        let q = library_query(library_id, start, limit);
        let resp = self.get("/Items").query(&q).timeout(Duration::from_secs(180)).send().await?;
        if !resp.status().is_success() {
            bail!(i18n::t("server.jellyfin.answered_for", &[("status", resp.status().to_string().into()), ("path", "/Items".into())]));
        }
        let mut v: Value = json_of(resp, page_of(limit)).await?;
        let total = v["TotalRecordCount"].as_u64().unwrap_or(0) as usize;
        let items = match v["Items"].take() {
            Value::Array(a) => a,
            _ => vec![],
        };
        Ok((items, total))
    }

    /// Those of `ids` that are still in a library, read as the library read reads them. Paging by position misses the
    /// item at a page's edge whenever one before it is deleted mid-read, so what a read did not see is asked after by id
    /// before it is called removed.
    pub async fn items_by_ids(&self, library_id: &str, ids: &[String]) -> Result<Vec<Value>> {
        let mut q: Vec<(&'static str, String)> = library_query(library_id, 0, ids.len()).into_iter().filter(|(k, _)| !matches!(*k, "StartIndex" | "EnableTotalRecordCount")).collect();
        q.push(("Ids", bare_list(ids)));
        let resp = self.get("/Items").query(&q).timeout(Duration::from_secs(180)).send().await?;
        if !resp.status().is_success() {
            bail!(i18n::t("server.jellyfin.answered_for", &[("status", resp.status().to_string().into()), ("path", "/Items".into())]));
        }
        let mut v: Value = json_of(resp, page_of(ids.len())).await?;
        Ok(match v["Items"].take() {
            Value::Array(a) => a,
            _ => vec![],
        })
    }

    /// One page of a library's films and shows with their cast and crew, and nothing else. Asked
    /// separately from `items_page`: people on every episode would multiply that read for no gain.
    pub async fn people_page(&self, library_id: &str, start: usize, limit: usize) -> Result<Vec<Value>> {
        let q = [
            ("ParentId", crate::ids::bare(library_id).to_string()),
            ("Recursive", "true".into()),
            ("IncludeItemTypes", "Movie,Series".into()),
            ("Fields", "People".into()),
            ("ExcludeLocationTypes", "Virtual".into()),
            ("CollapseBoxSetItems", "false".into()),
            ("EnableUserData", "false".into()),
            ("EnableImages", "false".into()),
            ("SortBy", "DateCreated,SortName".into()),
            ("SortOrder", "Ascending".into()),
            ("StartIndex", start.to_string()),
            ("Limit", limit.to_string()),
            ("EnableTotalRecordCount", "false".into()),
        ];
        let resp = self.get("/Items").query(&q).timeout(Duration::from_secs(180)).send().await?;
        if !resp.status().is_success() {
            bail!(i18n::t("server.jellyfin.answered_for", &[("status", resp.status().to_string().into()), ("path", "/Items".into())]));
        }
        let mut v: Value = json_of(resp, page_of(limit)).await?;
        Ok(match v["Items"].take() {
            Value::Array(a) => a,
            _ => vec![],
        })
    }

    async fn get_array(&self, path: &str, query: &[(&str, String)]) -> Result<Vec<Value>> {
        match self.get_json(path, query).await? {
            Value::Array(a) => Ok(a),
            mut v => match v["Items"].take() {
                Value::Array(a) => Ok(a),
                _ => bail!("unexpected response for {path}"),
            },
        }
    }

    /// Every device that has ever signed in, not just the ones with a session right now.
    pub async fn devices(&self) -> Result<Vec<Value>> {
        self.get_array("/Devices", &[]).await
    }

    pub async fn plugins(&self) -> Result<Vec<Value>> {
        self.get_array("/Plugins", &[]).await
    }

    pub async fn scheduled_tasks(&self) -> Result<Vec<Value>> {
        self.get_array("/ScheduledTasks", &[("isHidden", "false".into())]).await
    }

    /// Every task, the ones Jellyfin hides in its own dashboard included: "what is running right now"
    /// must not leave something out because Jellyfin does not usually draw it.
    pub async fn scheduled_tasks_all(&self) -> Result<Vec<Value>> {
        self.get_array("/ScheduledTasks", &[]).await
    }

    /// Disk usage per library and system folder. Only exists on Jellyfin 10.11+.
    pub async fn storage(&self) -> Option<Value> {
        self.get_json("/System/Info/Storage", &[]).await.ok()
    }

    /// One page of a user's items matching a Jellyfin filter (`IsPlayed`, `IsFavorite`), with their UserData.
    pub async fn user_items_page(&self, user_id: &str, filter: &str, types: &str, start: usize, limit: usize) -> Result<Vec<Value>> {
        let q = [
            ("userId", crate::ids::bare(user_id).to_string()),
            ("Recursive", "true".into()),
            ("Filters", filter.to_string()),
            ("IncludeItemTypes", types.to_string()),
            ("EnableUserData", "true".into()),
            ("EnableImages", "false".into()),
            ("EnableTotalRecordCount", "false".into()),
            ("StartIndex", start.to_string()),
            ("Limit", limit.to_string()),
        ];
        let resp = self.get("/Items").query(&q).timeout(Duration::from_secs(120)).send().await?;
        if !resp.status().is_success() {
            bail!(i18n::t("server.jellyfin.answered_for_user_items", &[("status", resp.status().to_string().into())]));
        }
        let mut v: Value = json_of(resp, page_of(limit)).await?;
        Ok(match v["Items"].take() {
            Value::Array(a) => a,
            _ => vec![],
        })
    }

    pub async fn activity_log(&self, start: usize, limit: usize, min_date: Option<&str>) -> Result<(Vec<Value>, usize)> {
        let mut q = vec![("startIndex", start.to_string()), ("limit", limit.to_string())];
        if let Some(d) = min_date {
            q.push(("minDate", d.to_string()));
        }
        let mut v = self.get_json_within("/System/ActivityLog/Entries", &q, page_of(limit)).await?;
        let total = v["TotalRecordCount"].as_u64().unwrap_or(0) as usize;
        let items = match v["Items"].take() {
            Value::Array(a) => a,
            _ => vec![],
        };
        Ok((items, total))
    }

    /// Fetch an image. `Ok(None)` when Jellyfin has none.
    pub async fn image(&self, path: &str, width: u32) -> Result<Option<(Vec<u8>, String)>> {
        let resp = self
            .get(path)
            .header(reqwest::header::ACCEPT, "image/*")
            .query(&[("fillWidth", width.to_string()), ("quality", "90".into())])
            .timeout(Duration::from_secs(20))
            .send()
            .await?;
        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            bail!("Jellyfin answered {} for image", resp.status());
        }
        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("image/jpeg")
            .to_string();
        // A picture larger than any poster is no picture.
        Ok(crate::services::body_at_most(resp, IMAGE_MAX).await?.map(|b| (b, ct)))
    }

    /// A title's theme song, as it is stored (`static`, never transcoded): `(bytes, content type)`, or `Ok(None)` when it
    /// has none. The recap's story plays it (`GET /api/theme/item/{id}`).
    pub async fn theme_song(&self, item_id: &str) -> Result<Option<(Vec<u8>, String)>> {
        let resp = self.get(&format!("/Items/{}/ThemeSongs", crate::ids::bare(item_id))).timeout(Duration::from_secs(20)).send().await?;
        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            bail!("Jellyfin answered {} for theme songs", resp.status());
        }
        let Some(song) = theme_song_id(&json_of::<Value>(resp, READ).await?) else { return Ok(None) };
        let resp = self.get(&format!("/Audio/{song}/stream")).query(&[("static", "true")]).timeout(Duration::from_secs(60)).send().await?;
        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            bail!("Jellyfin answered {} for a theme song", resp.status());
        }
        let ct = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).filter(|c| c.starts_with("audio/")).unwrap_or("audio/mpeg").to_string();
        Ok(crate::services::body_at_most(resp, THEME_MAX).await?.map(|b| (b, ct)))
    }

    /// The first portrait Jellyfin's providers offer for a person (`/Items/{id}/RemoteImages`), as a web address; `None`
    /// when they offer none. A read: the download is `download_portrait`.
    pub async fn remote_portrait(&self, person_id: &str) -> Result<Option<String>> {
        let q = [("Type", "Primary".to_string()), ("Limit", "5".into()), ("IncludeAllLanguages", "true".into())];
        let answer = self.get_json(&format!("/Items/{}/RemoteImages", crate::ids::bare(person_id)), &q).await?;
        Ok(crate::portraits::first_remote_image(&answer))
    }

    /// **A write** (2.4.0, one of the two FinStats makes; see `crate::portraits`): Jellyfin downloads `url` as the
    /// person's portrait.
    pub async fn download_portrait(&self, person_id: &str, url: &str) -> Result<()> {
        let path = format!("/Items/{}/RemoteImages/Download", crate::ids::bare(person_id));
        self.post_empty(&path, &portrait_download_query(url)).await
    }

    /// The provider ids (`ProviderIds`) of these people, by their id as FinStats keeps it. A read.
    pub async fn provider_ids(&self, ids: &[String]) -> Result<std::collections::HashMap<String, Value>> {
        let q = [("Ids", bare_list(ids)), ("Fields", "ProviderIds".into()), ("EnableImages", "false".into()), ("EnableUserData", "false".into())];
        let mut v = self.get_json_within("/Items", &q, page_of(ids.len())).await?;
        Ok(match v["Items"].take() {
            Value::Array(a) => a.into_iter().filter_map(|mut it| Some((crate::ids::from_first(it["Id"].as_str()?), it["ProviderIds"].take()))).collect(),
            _ => Default::default(),
        })
    }

    /// Jellyfin's Identify search for a person by name (`POST /Items/RemoteSearch/Person`): what its providers know by
    /// that name, each with their ids and a picture. A POST that changes nothing.
    pub async fn search_person(&self, person_id: &str, name: &str) -> Result<Value> {
        let path = "/Items/RemoteSearch/Person";
        let resp = self
            .http
            .post(format!("{}{}", self.base, path))
            .header("Authorization", self.auth_header(self.token.as_deref()))
            .json(&person_search_body(person_id, name))
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .with_context(|| format!("POST {path}"))?;
        if !resp.status().is_success() {
            bail!(i18n::t("server.jellyfin.answered_for", &[("status", resp.status().to_string().into()), ("path", path.into())]));
        }
        json_of(resp, READ).await
    }

    /// A POST with no body whose answer says only whether it worked.
    async fn post_empty(&self, path: &str, query: &[(&str, String)]) -> Result<()> {
        let resp = self
            .http
            .post(format!("{}{}", self.base, path))
            .header("Authorization", self.auth_header(self.token.as_deref()))
            .query(query)
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .with_context(|| format!("POST {path}"))?;
        if !resp.status().is_success() {
            bail!(i18n::t("server.jellyfin.answered_for", &[("status", resp.status().to_string().into()), ("path", path.into())]));
        }
        Ok(())
    }
}

/// `download_portrait`'s question: this picture, as the primary one.
fn portrait_download_query(url: &str) -> Vec<(&'static str, String)> {
    vec![("Type", "Primary".into()), ("ImageUrl", url.to_string())]
}

/// `search_person`'s question: this name, for this person.
fn person_search_body(person_id: &str, name: &str) -> Value {
    serde_json::json!({ "SearchInfo": { "Name": name }, "ItemId": crate::ids::bare(person_id) })
}

/// The first of a title's theme songs (`/Items/{id}/ThemeSongs`) whose id is an id, normalised; never a path. It is
/// Jellyfin's own id and goes straight back to it, so it is never given a server.
pub fn theme_song_id(answer: &Value) -> Option<String> {
    answer["Items"].as_array()?.iter().filter_map(|it| it["Id"].as_str()).map(crate::ids::plain).find(|id| id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit()))
}

/// The library read's question: every real item of one library, with what FinStats keeps of it.
fn library_query(library_id: &str, start: usize, limit: usize) -> Vec<(&'static str, String)> {
    vec![
        ("ParentId", crate::ids::bare(library_id).to_string()),
        ("Recursive", "true".into()),
        ("IncludeItemTypes", ITEM_TYPES.into()),
        ("Fields", "Genres,DateCreated,MediaSources,Path,Overview,OriginalTitle,ProviderIds,Studios,Tags".into()),
        // Missing and unaired episodes exist in Jellyfin as virtual items without a file. They are
        // not part of the library as far as statistics go.
        ("ExcludeLocationTypes", "Virtual".into()),
        // With "group movies into collections" on, Jellyfin answers with the BoxSet *instead of* the
        // films inside it. Everything in a collection would be missing, and then flagged as removed.
        ("CollapseBoxSetItems", "false".into()),
        ("EnableUserData", "false".into()),
        ("EnableImageTypes", "Primary,Backdrop".into()),
        ("ImageTypeLimit", "1".into()),
        ("SortBy", "DateCreated,SortName".into()),
        ("SortOrder", "Ascending".into()),
        ("StartIndex", start.to_string()),
        ("Limit", limit.to_string()),
        ("EnableTotalRecordCount", (start == 0).to_string()),
    ]
}

/// What Jellyfin saved in one library since a moment (unix seconds): the library read's question for only the
/// items changed since, with their cast and crew as well: a few items, where the library read has thousands.
pub fn changed_query(library_id: &str, since: i64, start: usize, limit: usize) -> Vec<(&'static str, String)> {
    let since = crate::dates::iso(since).unwrap_or_default();
    let mut q = library_query(library_id, start, limit);
    for (k, v) in q.iter_mut() {
        if *k == "Fields" {
            v.push_str(",People");
        }
    }
    q.push(("MinDateLastSaved", since));
    q
}

/// The ids of what one person may see in one library: the library read's question asked as them, so Jellyfin applies
/// their rating cap, blocked and allowed tags and unrated kinds itself (`access.rs`).
pub fn visible_query(library_id: &str, user_id: &str, start: usize, limit: usize) -> Vec<(&'static str, String)> {
    let mut q: Vec<(&'static str, String)> = library_query(library_id, start, limit)
        .into_iter()
        .filter(|(k, _)| !matches!(*k, "Fields" | "EnableImageTypes" | "ImageTypeLimit" | "EnableTotalRecordCount"))
        .collect();
    q.extend([("UserId", crate::ids::bare(user_id).to_string()), ("EnableImages", "false".into()), ("EnableTotalRecordCount", "false".into())]);
    q
}

/// The people Jellyfin saved since a moment, with their portraits' tags and nothing else. A portrait replaced in
/// Jellyfin re-saves the person, never the titles they are in, so `changed_query` cannot see it.
pub fn people_changed_query(since: i64, start: usize, limit: usize) -> Vec<(&'static str, String)> {
    let since = crate::dates::iso(since).unwrap_or_default();
    vec![
        ("IncludeItemTypes", "Person".into()),
        ("Recursive", "true".into()),
        ("MinDateLastSaved", since),
        ("EnableUserData", "false".into()),
        ("EnableImageTypes", "Primary".into()),
        ("ImageTypeLimit", "1".into()),
        ("SortBy", "SortName".into()),
        ("StartIndex", start.to_string()),
        ("Limit", limit.to_string()),
        ("EnableTotalRecordCount", "false".into()),
    ]
}

/// Jellyfin's own "Scan Media Library" task in a list of tasks: (is it running right now, when it last
/// finished). `None` when the list holds no such task. Pure, so one read of `/ScheduledTasks` can answer
/// this and still be worth something to `jobs::observe`.
pub fn scan_status(tasks: &[Value]) -> Option<(bool, Option<i64>)> {
    tasks.iter().find(|t| t["Key"].as_str() == Some("RefreshLibrary") || t["Name"].as_str() == Some("Scan Media Library")).map(|t| {
        let running = t["State"].as_str().is_some_and(|s| s != "Idle");
        let finished = t["LastExecutionResult"]["EndTimeUtc"].as_str().and_then(crate::db::parse_ts);
        (running, finished)
    })
}

/// A title's own page in Jellyfin's web app, at `base` (the address people use, or FinStats' own). Jellyfin knows the
/// title by its own id, without the server FinStats keeps in front of it.
pub fn web_link(base: &str, item_id: &str) -> String {
    format!("{}/web/#/details?id={}", base.trim().trim_end_matches('/'), crate::ids::bare(item_id))
}

/// Ids as Jellyfin takes a list of them: its own, with commas between.
fn bare_list(ids: &[String]) -> String {
    ids.iter().map(|id| crate::ids::bare(id)).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The id FinStats puts into `/Audio/{id}/stream` comes from Jellyfin's answer: only an id is used, never a path.
    #[test]
    fn a_theme_song_is_the_first_one_that_is_an_id() {
        let answer = serde_json::json!({ "Items": [{ "Id": "../../System/Info" }, { "Id": "0123456789ABCDEF0123456789ABCDEF" }, { "Id": "fedcba9876543210fedcba9876543210" }] });
        assert_eq!(theme_song_id(&answer).as_deref(), Some("0123456789abcdef0123456789abcdef"));
        assert_eq!(theme_song_id(&serde_json::json!({ "Items": [] })), None);
        assert_eq!(theme_song_id(&serde_json::json!({ "Items": [{ "Id": "a-b" }] })), None);
        assert_eq!(theme_song_id(&serde_json::json!(null)), None);
    }

    #[test]
    fn a_sign_in_says_whether_jellyfin_lets_the_person_in_from_outside() {
        // Jellyfin judges "allow remote connections" on the address that asks, which at a sign-in through FinStats is
        // FinStats' own: so FinStats reads the switch and applies it to the real one. Jellyfin's default is on.
        assert!(!remote_access(&json!({ "Policy": { "EnableRemoteAccess": false } })));
        assert!(remote_access(&json!({ "Policy": { "EnableRemoteAccess": true } })));
        assert!(remote_access(&json!({ "Policy": {} })), "a Jellyfin that does not say keeps its default");
    }

    #[test]
    fn a_person_is_searched_for_by_their_name_and_their_own_item() {
        assert_eq!(person_search_body("p1", "Ada Lovelace"), serde_json::json!({ "SearchInfo": { "Name": "Ada Lovelace" }, "ItemId": "p1" }));
    }

    #[test]
    fn a_portrait_is_downloaded_as_the_persons_primary_picture_only() {
        let q: std::collections::HashMap<_, _> = portrait_download_query("https://image.tmdb.org/t/p/original/a.jpg").into_iter().collect();
        assert_eq!(q["Type"], "Primary");
        assert_eq!(q["ImageUrl"], "https://image.tmdb.org/t/p/original/a.jpg");
    }

    #[test]
    fn a_look_for_changed_people_asks_for_people_and_their_portraits_only() {
        let q = people_changed_query(1_790_685_895, 1000, 1000);
        let get = |k: &str| q.iter().find(|(key, _)| *key == k).map(|(_, v)| v.as_str());
        assert_eq!(get("MinDateLastSaved"), Some("2026-09-29T12:44:55Z"));
        assert_eq!(get("IncludeItemTypes"), Some("Person"));
        assert_eq!(get("Recursive"), Some("true"), "people belong to no library");
        assert_eq!(get("EnableImageTypes"), Some("Primary"));
        assert_eq!((get("StartIndex"), get("Limit")), (Some("1000"), Some("1000")));
        assert!(get("Fields").is_none() && get("ParentId").is_none());
    }

    #[test]
    fn a_look_for_changes_asks_the_library_reads_question_for_what_was_saved_since() {
        let q = changed_query("lib1", 1_790_685_895, 0, 200);
        let get = |k: &str| q.iter().find(|(key, _)| *key == k).map(|(_, v)| v.as_str());
        assert_eq!(get("MinDateLastSaved"), Some("2026-09-29T12:44:55Z"));
        assert_eq!(get("ParentId"), Some("lib1"), "an item is stored under its library");
        let fields = get("Fields").unwrap_or_default();
        assert!(fields.contains("People"), "cast and crew change too: {fields}");
        // Everything else is the library read's own question, so a changed item is stored exactly as a read stores it.
        for (k, v) in library_query("lib1", 0, 200) {
            if k != "Fields" {
                assert_eq!(get(k), Some(v.as_str()), "{k}");
            }
        }
        assert!(library_query("lib1", 0, 200).iter().find(|(k, _)| *k == "Fields").is_some_and(|(_, f)| fields.starts_with(f.as_str())));
    }

    /// What one person may see in a library is asked as that person: the library read's own question, answered by
    /// Jellyfin for them (it applies their rating cap, tags and unrated kinds itself), with ids and nothing else.
    #[test]
    fn a_read_of_what_one_person_may_see_is_the_library_reads_question_asked_as_them() {
        let q = visible_query("lib1", "u1", 400, 200);
        let get = |k: &str| q.iter().find(|(key, _)| *key == k).map(|(_, v)| v.as_str());
        assert_eq!((get("ParentId"), get("UserId")), (Some("lib1"), Some("u1")));
        for k in ["Recursive", "IncludeItemTypes", "ExcludeLocationTypes", "CollapseBoxSetItems", "SortBy", "SortOrder"] {
            assert_eq!(get(k), library_query("lib1", 0, 200).iter().find(|(key, _)| *key == k).map(|(_, v)| v.as_str()), "{k}");
        }
        assert_eq!((get("StartIndex"), get("Limit")), (Some("400"), Some("200")));
        assert_eq!((get("EnableImages"), get("EnableUserData")), (Some("false"), Some("false")), "ids only");
        assert!(get("Fields").is_none(), "nothing but ids");
    }

    /// Only a path of `/web` is Jellyfin's web client; a host that happens to be called "web" is not.
    #[test]
    fn a_host_called_web_is_a_host_and_the_web_client_path_is_still_dropped() {
        assert_eq!(normalize_url("http://web:8096/web/").unwrap(), "http://web:8096");
        assert_eq!(normalize_url("web").unwrap(), "http://web");
        assert_eq!(normalize_url("https://webhost.example/jf/web/index.html").unwrap(), "https://webhost.example/jf");
        assert_eq!(normalize_url("http://192.168.1.10:8096/web").unwrap(), "http://192.168.1.10:8096");
        assert_eq!(normalize_url("http://192.168.1.10:8096/webapp").unwrap(), "http://192.168.1.10:8096/webapp");
    }

    #[test]
    fn a_title_opens_on_its_own_page_in_jellyfins_web_app() {
        assert_eq!(web_link("https://jellyfin.example.com", "0123456789abcdef0123456789abcdef"), "https://jellyfin.example.com/web/#/details?id=0123456789abcdef0123456789abcdef");
        assert_eq!(web_link("http://192.168.1.10:8096/jf/", "abc"), "http://192.168.1.10:8096/jf/web/#/details?id=abc", "one slash, however the address was typed");
    }

    #[test]
    fn a_socket_url_keeps_the_host_the_port_and_the_path_behind_a_proxy() {
        assert_eq!(socket_url_of("http://box:8096").unwrap(), "ws://box:8096/socket");
        assert_eq!(socket_url_of("https://media.example").unwrap(), "wss://media.example/socket");
        assert_eq!(socket_url_of("https://media.example/jellyfin").unwrap(), "wss://media.example/jellyfin/socket");
        assert_eq!(socket_url_of("http://192.168.1.10:8096/").unwrap(), "ws://192.168.1.10:8096/socket");
        assert!(socket_url_of("box:8096").is_err(), "an address without a scheme never reaches here");
    }

    /// Jellyfin 12 turns its old ways of signing in off, `?api_key=` among them, and answers it 401; `?ApiKey=` is the one
    /// every version FinStats supports (10.9 and newer) takes.
    #[test]
    fn the_key_in_the_sockets_address_is_named_as_jellyfin_12_takes_it() {
        let jf = Jellyfin::new(Client::new(), "http://box:8096", Some("a b".into()), "dev 1");
        assert_eq!(jf.socket_url_with_key().unwrap(), "ws://box:8096/socket?ApiKey=a%20b&deviceId=dev%201");
    }

    #[test]
    fn the_key_in_a_query_is_encoded() {
        assert_eq!(urlencode("abc123"), "abc123");
        assert_eq!(urlencode("a b&c=d"), "a%20b%26c%3Dd");
    }

    /// A Jellyfin on a free port answering every GET with `body`, as JSON.
    async fn answering(body: Vec<u8>) -> Jellyfin {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body = axum::body::Bytes::from(body);
        let app = axum::Router::new().fallback(move || {
            let body = body.clone();
            async move { ([("content-type", "application/json")], body) }
        });
        tokio::spawn(async move { axum::serve(listener, app).await });
        Jellyfin::new(http_client(), &format!("http://{addr}"), Some("key".into()), "test")
    }

    /// The secret is in the address of one question, and an HTTP error names its address: what is said of it goes into the
    /// log. One that cannot be reached, and one that breaks off in the middle of its answer.
    #[tokio::test]
    async fn what_is_said_of_a_quick_connect_question_never_holds_its_secret() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let jf = Jellyfin::new(http_client(), &format!("http://{addr}"), None, "test");
        let said = |r: Result<bool, QuickError>| match r { Err(QuickError::Other(e)) => e, _ => panic!("that was an answer") };
        let cut = tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let (mut s, _) = listener.accept().await.unwrap();
            let _ = s.read(&mut [0; 4096]).await;
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 500\r\n\r\n{").await.unwrap();
        });
        let broken_off = said(jf.quick_connect_approved("5ECRE7").await);
        cut.await.unwrap();
        let unreachable = said(jf.quick_connect_approved("5ECRE7").await);
        for e in [broken_off, unreachable] {
            assert!(!e.is_empty() && !e.contains("5ECRE7") && !e.contains("QuickConnect"), "{e}");
        }
    }

    /// What a code is made of goes into an address and onto a page; an answer with anything else in it is no code.
    #[tokio::test]
    async fn a_quick_connect_code_is_letters_and_digits() {
        for (answer, good) in [
            (r#"{"Secret":"AB12","Code":"123456"}"#, true),
            (r#"{"Secret":"AB12","Code":"<b>1</b>"}"#, false),
            (r#"{"Secret":"a&ApiKey=x","Code":"123456"}"#, false),
            (r#"{"Secret":"AB12","Code":""}"#, false),
            (r#"{"Code":"123456"}"#, false),
        ] {
            assert_eq!(answering(answer.into()).await.quick_connect_begin().await.is_ok(), good, "{answer}");
        }
        assert!(answering(b"true".to_vec()).await.quick_connect_enabled().await.unwrap());
        assert!(!answering(b"false".to_vec()).await.quick_connect_enabled().await.unwrap());
        assert!(answering(b"\"yes\"".to_vec()).await.quick_connect_enabled().await.is_err());
    }

    /// An answer that names no user signed nobody in, whichever question it answers.
    #[tokio::test]
    async fn an_answer_that_names_nobody_is_not_a_sign_in() {
        for nobody in [r#"{"AccessToken":"t"}"#, r#"{"User":{"Name":"alice","Id":""},"AccessToken":"t"}"#] {
            let jf = answering(nobody.into()).await;
            assert!(matches!(jf.authenticate("alice", "x").await, Err(AuthError::Other(_))));
            assert!(matches!(jf.authenticate_with_quick_connect("AB12").await, Err(QuickError::Other(_))));
        }
    }

    /// `n` empty objects in a list, the cheapest values JSON can hold: a few kilobytes of gzip become millions of them.
    fn empties(n: usize, wrap: bool) -> Vec<u8> {
        let list = format!("[{}{{}}]", "{},".repeat(n - 1));
        match wrap {
            true => format!("{{\"Items\":{list},\"TotalRecordCount\":{n}}}").into_bytes(),
            false => list.into_bytes(),
        }
    }

    /// The sessions are a few kilobytes a person; an answer of megabytes of empty sessions is refused, not built into
    /// gigabytes of memory.
    #[tokio::test]
    async fn a_flood_of_sessions_is_refused() {
        let jf = answering(empties(3_000_000, false)).await;
        assert!(jf.sessions().await.is_err(), "nine megabytes of empty sessions were read");
    }

    /// Jellyfin repeats in every session the whole queue its player reported, each title in full up to 10.11: somebody who
    /// queued a long show took the list past any limit, and nobody's plays were recorded for as long as it was queued.
    /// Nobody reads the queue, so it is read past.
    #[tokio::test]
    async fn a_long_queue_in_one_session_hides_nobody_else() {
        let queue = format!(r#"[{}]"#, vec![format!(r#"{{"Id":"e","MediaStreams":[{{}},{{}},{{}}],"Overview":"{}"}}"#, "x".repeat(40_000)); 500].join(","));
        let body = format!(
            r#"[{{"Id":"a","UserId":"u1","NowPlayingQueue":{queue},"NowPlayingItem":{{"Id":"e"}}}},{{"Id":"b","UserId":"u2","NowPlayingQueueFullItems":{queue},"NowPlayingItem":{{"Id":"f"}}}}]"#
        );
        assert!(body.len() > 20 << 20);
        let frame = format!(r#"{{"MessageType":"Sessions","Data":{}}}"#, body.replace("NowPlayingQueue", "nowPlayingQueue"));
        let got = answering(body.into_bytes()).await.sessions().await.unwrap();
        assert_eq!(got.iter().map(|s| s["NowPlayingItem"]["Id"].as_str().unwrap()).collect::<Vec<_>>(), ["e", "f"]);
        assert!(got.iter().all(|s| s.get("NowPlayingQueue").is_none() && s.get("NowPlayingQueueFullItems").is_none()), "a queue was kept");
        let crate::socket::Msg::Sessions(pushed) = crate::socket::parse(&frame) else { panic!("a pushed list with a long queue was not read") };
        assert_eq!(pushed, got);
    }

    /// A page of the library is paid for by the items it asked for: a page of one item holding a million values is
    /// refused, whichever read asked for it.
    #[tokio::test]
    async fn a_library_page_holding_more_than_its_items_can_is_refused() {
        let jf = answering(empties(1_000_000, true)).await;
        assert!(jf.items_page("lib", 0, 1).await.is_err(), "a page of one item held a million");
        assert!(jf.changed_page("lib", 0, 0, 1).await.is_err(), "a page of one changed item held a million");
        assert!(jf.people_page("lib", 0, 1).await.is_err(), "a page of one person held a million");
    }

    /// Any other read is refused past a few million values: no list of users, devices or tasks comes near.
    #[tokio::test]
    async fn any_read_holding_millions_of_values_is_refused() {
        let jf = answering(empties(5_000_000, false)).await;
        assert!(jf.users().await.is_err(), "five million empty users were read");
    }

    /// A real page of the library, items with every stream and version a large file has, still reads whole.
    #[tokio::test]
    async fn a_real_page_of_a_large_library_still_reads() {
        let stream: serde_json::Map<String, Value> = (0..40).map(|i| (format!("Field{i}"), json!("value"))).collect();
        let source = json!({ "Id": "s", "MediaStreams": vec![Value::Object(stream); 40] });
        let item = json!({ "Id": "i", "Name": "A film", "MediaSources": [source.clone(), source], "People": vec![json!({ "Name": "A", "Id": "p", "Role": "r", "Type": "Actor" }); 100] });
        let page = serde_json::to_vec(&json!({ "Items": vec![item; 500], "TotalRecordCount": 500 })).unwrap();
        let jf = answering(page).await;
        let (items, total) = jf.items_page("lib", 0, 500).await.expect("a real page was refused");
        assert_eq!((items.len(), total), (500, 500));
    }
}
