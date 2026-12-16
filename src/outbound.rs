//! Everywhere FinStats can reach, in one list.
//!
//! The README and the docs (`finstats/privacy.md`, `finstats/security.md` in github.com/finstats/docs) promise that nothing about you leaves your network and that
//! FinStats talks to your Jellyfin and, unless you say otherwise, to nothing else. A promise the
//! owner cannot check is only a sentence, so this is the same claim assembled from what the running
//! program actually knows: the collector's own connection, the two switches that can reach outside,
//! each connection the owner entered under Settings, and every notification destination, the only
//! rows here FinStats *sends* to rather than reads from.
//!
//! Nothing new is recorded for it. Every row is read from something that was already being kept:
//! the collector status, the addresses a lookup has produced, the geolocation file on disk, each
//! service's last good read and each destination's last accepted message. So this page cannot itself
//! be the reason FinStats knows something. Hosts only, never a key: neither `Service` nor
//! `notify::Target` even implements `Serialize`, and a destination's address is a credential of its own.

use serde_json::{Value, json};

use crate::db::rusqlite::Connection;
use crate::i18n::t;
use crate::state::{App, CollectorStatus, Settings};

/// One destination, as the page shows it.
pub struct Dest {
    pub id: String,
    /// What it is, in the owner's words.
    pub what: String,
    /// Host and port, never a path, never a key.
    pub hosts: Vec<String>,
    /// Why FinStats would talk to it at all.
    pub why: String,
    /// `always` (FinStats is useless without it), `on`, or `off`.
    pub state: &'static str,
    /// When it last answered, as far as anything already recorded knows. `None` when never, or when
    /// nothing keeps that (an address looked up before this version, say).
    pub last_at: Option<i64>,
    /// What went wrong last, when something did.
    pub error: Option<String>,
}

impl Dest {
    fn json(&self) -> Value {
        json!({ "id": self.id, "what": self.what, "hosts": self.hosts, "why": self.why,
                "state": self.state, "last_at": self.last_at, "error": self.error })
    }
}

/// Only the host (and port) of a URL the owner typed: the path may carry a base, and a base is
/// nobody's business on a page about *where* traffic goes.
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    // Never a login the address carries.
    authority.rsplit_once('@').map_or(authority, |(_, host)| host).to_string()
}

/// One connection as this page needs it.
pub struct ServiceRow {
    pub id: i64,
    /// What it is, as people read it: "Sonarr".
    pub kind: &'static str,
    pub name: String,
    pub url: String,
    pub enabled: bool,
    /// Its last good read, and what went wrong last.
    pub last_ok_at: Option<i64>,
    pub last_error: Option<crate::services::Said>,
}

/// One notification destination. The only rows here that FinStats *sends* to rather than reads from. No `Debug`: its
/// address is a credential of its own.
pub struct TargetRow {
    pub id: i64,
    /// Its channel's key, named in the reader's language here.
    pub kind: &'static str,
    pub name: String,
    pub url: String,
    /// Whose it is, by name; the server's own are nobody's.
    pub owner: Option<String>,
    pub enabled: bool,
    /// The last message it took, and what went wrong last.
    pub last_ok_at: Option<i64>,
    pub last_error: Option<String>,
}

const ON: &str = "on";
const OFF: &str = "off";

/// The list, built from what is already known. Pure, so the shape of the answer is testable and the
/// rule "a switch that is off means nothing is contacted" is a test rather than a hope.
#[allow(clippy::too_many_arguments)]
pub fn destinations(
    jellyfin_url: Option<&str>,
    collector: &CollectorStatus,
    settings: &Settings,
    lookup_services: &[String],
    last_lookup_at: Option<i64>,
    geoip_from_env: bool,
    geoip_built_at: Option<i64>,
    services: &[ServiceRow],
    targets: &[TargetRow],
) -> Vec<Dest> {
    let mut out = vec![];

    out.push(match jellyfin_url {
        Some(url) => Dest {
            id: "jellyfin".into(),
            what: t("server.outbound.jellyfin", &[]),
            hosts: vec![host_of(url)],
            why: t("server.outbound.jellyfin_why", &[]),
            state: "always",
            last_at: Some(collector.last_poll_at).filter(|at| *at > 0),
            error: collector.error.clone(),
        },
        None => Dest {
            id: "jellyfin".into(),
            what: t("server.outbound.jellyfin", &[]),
            hosts: vec![],
            why: t("server.outbound.jellyfin_off", &[]),
            state: OFF,
            last_at: None,
            error: None,
        },
    });

    out.push(Dest {
        id: "public_ip".into(),
        what: t("server.outbound.public_ip", &[]),
        hosts: lookup_services.iter().map(|u| host_of(u)).collect(),
        why: t("server.outbound.public_ip_why", &[]),
        state: if settings.public_ip_lookup { ON } else { OFF },
        last_at: last_lookup_at,
        error: None,
    });

    out.push(Dest {
        id: "geoip".into(),
        what: t("server.outbound.geoip", &[]),
        hosts: vec![host_of(&crate::geo::download_url("YYYY-MM"))],
        why: match geoip_from_env {
            true => t("server.outbound.geoip_env", &[]),
            false => t("server.outbound.geoip_why", &[]),
        },
        state: if !crate::schedule::effective("geoip", settings).is_empty() && !geoip_from_env { ON } else { OFF },
        last_at: geoip_built_at,
        error: None,
    });

    for s in services {
        out.push(Dest {
            id: format!("service:{}", s.id),
            what: format!("{} ({})", s.name, s.kind),
            hosts: vec![host_of(&s.url)],
            why: t("server.outbound.service_why", &[]),
            state: if s.enabled { ON } else { OFF },
            last_at: s.last_ok_at,
            error: s.last_error.as_ref().map(crate::services::Said::now),
        });
    }

    // The one kind of destination FinStats *sends* to. Nothing goes out but the events ticked for it.
    for d in targets {
        let kind = crate::channels::Channel::from_key(d.kind).map_or_else(|| d.kind.to_string(), crate::channels::Channel::title);
        out.push(Dest {
            id: format!("notify:{}", d.id),
            what: format!("{} ({kind})", d.name),
            hosts: vec![host_of(&d.url)],
            why: match &d.owner {
                Some(owner) => t("server.outbound.target_why_theirs", &[("owner", owner.into())]),
                None => t("server.outbound.target_why", &[]),
            },
            state: if d.enabled { ON } else { OFF },
            last_at: d.last_ok_at,
            error: d.last_error.clone(),
        });
    }

    out
}

/// `GET /api/outbound`: Jellyfin administrators only, like the connections it lists.
pub async fn outbound(
    axum::extract::State(app): axum::extract::State<App>,
    crate::auth::JellyfinAdmin(admin): crate::auth::JellyfinAdmin,
) -> crate::state::ApiResult {
    let settings = app.settings();
    let collector = app.collector.read().unwrap().clone();
    let jellyfin_url = app.config.read().unwrap().as_ref().map(|c| c.url.clone());
    let geo_status = crate::security::status_json(&app);
    let geoip_from_env = geo_status["from_env"].as_bool().unwrap_or(false);
    let geoip_built_at = geo_status["database"]["built_at"].as_i64();

    // The connections as a snapshot, so their lock is not held while each one's health is asked for.
    let services: Vec<_> = crate::services::all(&app)
        .iter()
        .map(|s| {
            let health = app.service_health.read().unwrap().get(&s.id).cloned();
            ServiceRow { id: s.id, kind: s.kind.label(), name: s.name.clone(), url: s.url.clone(), enabled: s.enabled, last_ok_at: health.as_ref().and_then(|h| h.last_ok_at), last_error: health.and_then(|h| h.last_error) }
        })
        .collect();

    let targets = app.db.call(move |c| notification_targets(c, (!admin.admin_of_everyone()).then_some(admin.id.as_str()))).await?;
    let last_lookup_at = app.db.call(|c| last_lookup(c)).await?;
    let list = destinations(
        jellyfin_url.as_deref(),
        &collector,
        &settings,
        &crate::network::services(),
        last_lookup_at,
        geoip_from_env,
        geoip_built_at,
        &services,
        &targets,
    );
    let on = list.iter().filter(|d| d.state != OFF).count();
    Ok(axum::Json(json!({ "destinations": list.iter().map(Dest::json).collect::<Vec<_>>(), "reachable": on, "total": list.len() })))
}

/// The notification destinations, read where they live. Host and name only: a destination's address is
/// itself a credential (a Discord webhook URL carries its token), so it never leaves the row it is in. `of`: through a
/// key for one person's own data, theirs and the server's, since a row says whose it is.
fn notification_targets(conn: &Connection, of: Option<&str>) -> anyhow::Result<Vec<TargetRow>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.kind, t.name, t.url, u.name, t.enabled, t.last_ok_at, t.last_error
         FROM notify_targets t LEFT JOIN users u ON u.id = t.owner_id
         WHERE ?1 IS NULL OR t.owner_id IS NULL OR t.owner_id = ?1 ORDER BY t.id",
    )?;
    let rows = stmt
        .query_map([of], |r| {
            let kind: String = r.get(1)?;
            let Some(kind) = crate::channels::Channel::from_key(&kind).map(crate::channels::Channel::key) else {
                return Ok(None); // a kind from a newer FinStats
            };
            Ok(Some(TargetRow { id: r.get(0)?, kind, name: r.get(2)?, url: r.get(3)?, owner: r.get(4)?, enabled: r.get(5)?, last_ok_at: r.get(6)?, last_error: r.get(7)? }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().flatten().collect())
}

/// When a lookup last produced an address. A lookup that answered nothing leaves no trace, which is
/// the honest thing for a page about what FinStats knows to say.
fn last_lookup(conn: &Connection) -> anyhow::Result<Option<i64>> {
    Ok(conn.query_row("SELECT MAX(last_seen) FROM home_addresses WHERE source = 'lookup'", [], |r| r.get(0))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dest(list: &[Dest], id: &str) -> (&'static str, Vec<String>) {
        let d = list.iter().find(|d| d.id == id).expect("a row for every destination, always");
        (d.state, d.hosts.clone())
    }

    #[test]
    fn a_url_is_reduced_to_its_host() {
        assert_eq!(host_of("http://nas:7878"), "nas:7878");
        assert_eq!(host_of("https://media.example:8096/jellyfin"), "media.example:8096");
        assert_eq!(host_of("https://download.db-ip.com/free/dbip-city-lite-2026-09.mmdb.gz"), "download.db-ip.com");
        // An address the owner wrote may carry a login: the host is shown, never that.
        assert_eq!(host_of("https://alice:hunter2@ip.example/?token=x"), "ip.example");
    }

    #[test]
    fn every_switch_that_is_off_is_listed_as_off() {
        let settings = Settings { public_ip_lookup: false, geoip_download: false, ..Default::default() };
        let list = destinations(
            Some("http://jellyfin.example:8096"),
            &CollectorStatus::default(),
            &settings,
            &["https://checkip.example".to_string()],
            None,
            false,
            None,
            &[ServiceRow { id: 3, kind: "Radarr", name: "Radarr 4K".into(), url: "http://nas:7878/radarr".into(), enabled: false, last_ok_at: None, last_error: None }],
            &[],
        );
        assert_eq!(dest(&list, "jellyfin"), ("always", vec!["jellyfin.example:8096".to_string()]));
        assert_eq!(dest(&list, "public_ip").0, "off");
        assert_eq!(dest(&list, "geoip").0, "off");
        assert_eq!(dest(&list, "service:3"), ("off", vec!["nas:7878".to_string()]), "a connection is listed by host and port, never by base path or key");
        assert_eq!(list.iter().filter(|d| d.state != "off").count(), 1, "with both switches off, Jellyfin is the only thing FinStats reaches");
    }

    #[test]
    fn a_notification_destination_is_listed_like_anything_else_finstats_can_reach() {
        let list = destinations(
            Some("http://jellyfin.example:8096"),
            &CollectorStatus::default(),
            &Settings { public_ip_lookup: false, geoip_download: false, ..Default::default() },
            &[],
            None,
            false,
            None,
            &[],
            &[
                TargetRow { id: 1, kind: "Discord", name: "Household".into(), url: "https://discord.com/api/webhooks/123/s3cret".into(), owner: None, enabled: true, last_ok_at: Some(50), last_error: None },
                TargetRow { id: 2, kind: "ntfy", name: "bob's phone".into(), url: "https://ntfy.sh".into(), owner: Some("bob".into()), enabled: false, last_ok_at: None, last_error: None },
            ],
        );
        assert_eq!(dest(&list, "notify:1"), ("on", vec!["discord.com".to_string()]), "the host, never the token in the path");
        assert_eq!(dest(&list, "notify:2").0, "off", "a destination that is switched off is contacted by nothing");
        let whose = list.iter().find(|d| d.id == "notify:2").map(|d| d.why.clone()).unwrap();
        assert!(whose.contains("bob"), "whose destination it is, is the point of listing it");
    }

    /// A row says whose destination it is, so a key for one person's own data reads the server's and theirs.
    #[test]
    fn somebody_elses_destination_is_left_out_of_a_key_for_ones_own_data() {
        let c = Connection::open_in_memory().unwrap();
        for m in crate::db::MIGRATIONS {
            c.execute_batch(m).unwrap();
        }
        c.execute_batch(
            "INSERT INTO users(id, name, updated_at) VALUES ('ua', 'alice', 1), ('ub', 'bob', 1);
             INSERT INTO notify_targets(id, name, kind, url, owner_id, created_at) VALUES (1, 'Household', 'webhook', 'https://hooks.example.com/x', NULL, 1),
               (2, 'Mine', 'ntfy', 'https://ntfy.sh', 'ua', 1), (3, 'Phone', 'ntfy', 'https://ntfy.sh', 'ub', 1);",
        )
        .unwrap();
        let ids = |of: Option<&str>| notification_targets(&c, of).unwrap().into_iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!((ids(None), ids(Some("ua"))), (vec![1, 2, 3], vec![1, 2]));
    }

    /// Since 2.0.4 the download is on when its job has a trigger: that is what makes it reach DB-IP.
    #[test]
    fn the_geoip_download_is_on_exactly_when_its_job_is_scheduled() {
        use crate::schedule::{Trigger, When};
        let with = |settings: &Settings| dest(&destinations(None, &CollectorStatus::default(), settings, &[], None, false, None, &[], &[]), "geoip").0;
        let mut s = Settings::default();
        assert_eq!(with(&s), "off");
        s.schedules.insert("geoip".into(), vec![Trigger::new(When::Weekly { day: 1, at_min: 240 })]);
        assert_eq!(with(&s), "on", "scheduled by hand, without the old switch");
        let s = Settings { geoip_download: true, schedules: [("geoip".to_string(), vec![])].into(), ..Default::default() };
        assert_eq!(with(&s), "off", "the old switch, but every trigger removed");
    }

    #[test]
    fn a_database_from_the_environment_is_never_downloaded() {
        let settings = Settings { geoip_download: true, ..Default::default() };
        let list = destinations(None, &CollectorStatus::default(), &settings, &[], None, true, Some(10), &[], &[]);
        assert_eq!(dest(&list, "geoip").0, "off", "the setting cannot switch on what FINSTATS_GEOIP_DB has taken over");
    }
}
