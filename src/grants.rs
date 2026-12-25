//! What an API key may open (2.5.0), in the shape of Cloudflare's API tokens: rows of a *group* and a *level* ("Activity:
//! Read"), whose data, from which addresses, and from when to when.
//!
//! Two rules hold everything here together:
//!
//! 1. **A key never holds more than its maker.** What a request with a key may do is the key's own permissions and its
//!    maker's, as both are now ([`KeyGrant::narrow`]). Nothing is copied when a key is made, so a permission taken from the
//!    maker is taken from every key of theirs on the next request.
//! 2. **One table says what every route takes** ([`ROUTES`]), read where a request proves who it is (`auth::resolve`), so
//!    no handler decides it and none can forget to. A route that is not in the table is refused to a key, and a test
//!    holds the table to the router.

use serde_json::{Value, json};

use crate::auth::Perms;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Read,
    /// Reading included.
    Edit,
}

impl Level {
    pub fn key(self) -> &'static str {
        match self {
            Level::Read => "read",
            Level::Edit => "edit",
        }
    }
}

/// Where a group stands in the selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Watching,
    Library,
    Pipeline,
    Yours,
    Server,
    Administration,
}

impl Area {
    pub const ALL: [Area; 6] = [Area::Watching, Area::Library, Area::Pipeline, Area::Yours, Area::Server, Area::Administration];
    pub fn key(self) -> &'static str {
        match self {
            Area::Watching => "watching",
            Area::Library => "library",
            Area::Pipeline => "pipeline",
            Area::Yours => "yours",
            Area::Server => "server",
            Area::Administration => "administration",
        }
    }
}

/// A thing a key may be let into. The order is the selector's, and each one's place in [`Grants`]' bits, which are never
/// stored: the database keeps the names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    NowPlaying,
    Activity,
    Statistics,
    Recap,
    Library,
    Health,
    Upcoming,
    Calendar,
    Requests,
    Downloads,
    Watchlist,
    Profile,
    Notifications,
    Keys,
    Server,
    Addresses,
    Security,
    Tasks,
    Settings,
    Imports,
    Connections,
    Backups,
    Audit,
    Access,
    Recommendations,
    Plugin,
}

/// What its maker must hold for a key to be given a permission.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Need {
    pub perms: Perms,
    /// A Jellyfin administrator's alone.
    pub admin: bool,
    /// Means nothing over one's own data alone: the key must reach everybody's.
    pub everyone: bool,
}

const NOTHING: Perms = Perms { see_everyone: false, see_network: false, see_server: false, see_downloads: false, notify: false, manage: false };
const FREE: Need = Need { perms: NOTHING, admin: false, everyone: false };
const MANAGE: Need = Need { perms: Perms { manage: true, ..NOTHING }, ..FREE };
const MANAGE_ALL: Need = Need { perms: Perms { manage: true, see_everyone: true, ..NOTHING }, everyone: true, ..FREE };
const SEE_SERVER: Need = Need { perms: Perms { see_server: true, ..NOTHING }, ..FREE };
const ADMIN: Need = Need { admin: true, ..FREE };
const ADMIN_OF_ALL: Need = Need { admin: true, everyone: true, ..FREE };

impl Group {
    pub const ALL: [Group; 26] = [
        Group::NowPlaying, Group::Activity, Group::Statistics, Group::Recap,
        Group::Library, Group::Health,
        Group::Upcoming, Group::Calendar, Group::Requests, Group::Downloads,
        Group::Watchlist, Group::Recommendations, Group::Profile, Group::Notifications, Group::Keys,
        Group::Server, Group::Plugin, Group::Addresses, Group::Security, Group::Tasks,
        Group::Settings, Group::Imports, Group::Connections, Group::Backups, Group::Audit, Group::Access,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Group::NowPlaying => "now_playing",
            Group::Activity => "activity",
            Group::Statistics => "statistics",
            Group::Recap => "recap",
            Group::Library => "library",
            Group::Health => "health",
            Group::Upcoming => "upcoming",
            Group::Calendar => "calendar",
            Group::Requests => "requests",
            Group::Downloads => "downloads",
            Group::Watchlist => "watchlist",
            Group::Profile => "profile",
            Group::Notifications => "notifications",
            Group::Keys => "keys",
            Group::Server => "server",
            Group::Addresses => "addresses",
            Group::Security => "security",
            Group::Tasks => "tasks",
            Group::Settings => "settings",
            Group::Imports => "imports",
            Group::Connections => "connections",
            Group::Backups => "backups",
            Group::Audit => "audit",
            Group::Access => "access",
            Group::Recommendations => "recommendations",
            Group::Plugin => "plugin",
        }
    }

    pub fn area(self) -> Area {
        match self {
            Group::NowPlaying | Group::Activity | Group::Statistics | Group::Recap => Area::Watching,
            Group::Library | Group::Health => Area::Library,
            Group::Upcoming | Group::Calendar | Group::Requests | Group::Downloads => Area::Pipeline,
            Group::Watchlist | Group::Recommendations | Group::Profile | Group::Notifications | Group::Keys => Area::Yours,
            Group::Server | Group::Plugin | Group::Addresses | Group::Security | Group::Tasks => Area::Server,
            Group::Settings | Group::Imports | Group::Connections | Group::Backups | Group::Audit | Group::Access => Area::Administration,
        }
    }

    /// What its maker must hold to give a key this, or `None` where there is no such level: nothing to change, or nothing
    /// a key may change (what outlives a key is done from a signed-in browser, `AuthUser::session_only`).
    pub fn need(self, level: Level) -> Option<Need> {
        use Level::{Edit, Read};
        Some(match (self, level) {
            (Group::NowPlaying | Group::Activity | Group::Statistics | Group::Recap | Group::Library, Read) => FREE,
            (Group::Upcoming | Group::Calendar | Group::Requests | Group::Keys, Read) => FREE,
            (Group::Watchlist | Group::Recommendations | Group::Profile, _) => FREE,
            // Everybody's picks at once, for the Jellyfin plugin to show each person their own. The plugin posts its
            // settings' seasons with the question, so what its key needs is edit.
            (Group::Plugin, _) => ADMIN_OF_ALL,
            (Group::Downloads, Read) => Need { perms: Perms { see_downloads: true, ..NOTHING }, ..FREE },
            (Group::Notifications, _) => Need { perms: Perms { notify: true, ..NOTHING }, ..FREE },
            (Group::Activity, Edit) => MANAGE,
            // The plays a lost title has, and those an import writes, are everybody's (`auth::Historian`).
            (Group::Library, Edit) | (Group::Imports, _) => MANAGE_ALL,
            (Group::Health | Group::Server, Read) => SEE_SERVER,
            (Group::Health, Edit) => Need { perms: Perms { see_server: true, manage: true, ..NOTHING }, ..FREE },
            (Group::Addresses, Read) => Need { perms: Perms { see_network: true, ..NOTHING }, ..FREE },
            (Group::Security, Read) => Need { perms: Perms { see_network: true, see_everyone: true, ..NOTHING }, everyone: true, ..FREE },
            (Group::Security, Edit) => Need { perms: Perms { see_network: true, see_everyone: true, manage: true, ..NOTHING }, everyone: true, ..FREE },
            (Group::Tasks | Group::Settings, _) => MANAGE,
            (Group::Connections, Read) => ADMIN,
            (Group::Backups, _) | (Group::Audit | Group::Access, Read) => ADMIN_OF_ALL,
            (
                Group::NowPlaying | Group::Statistics | Group::Recap | Group::Upcoming | Group::Calendar | Group::Requests | Group::Downloads | Group::Keys | Group::Server
                | Group::Addresses | Group::Connections | Group::Audit | Group::Access,
                Edit,
            ) => return None,
        })
    }

    pub fn levels(self) -> impl Iterator<Item = Level> {
        [Level::Read, Level::Edit].into_iter().filter(move |l| self.need(*l).is_some())
    }

    fn bit(self, level: Level) -> u64 {
        1 << (self as u64 * 2 + u64::from(level == Level::Edit))
    }
}

/// `activity:read`: how a permission is written in the API and the database.
pub fn name(group: Group, level: Level) -> String {
    format!("{}:{}", group.key(), level.key())
}

fn parse_one(s: &str) -> Option<(Group, Level)> {
    let (group, level) = s.split_once(':')?;
    let group = Group::ALL.into_iter().find(|g| g.key() == group)?;
    let level = match level {
        "read" => Level::Read,
        "edit" => Level::Edit,
        _ => return None,
    };
    group.need(level).map(|_| (group, level))
}

/// A set of permissions. Edit holds Read with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Grants(u64);

impl Grants {
    pub fn with(mut self, group: Group, level: Level) -> Self {
        self.0 |= group.bit(level);
        if level == Level::Edit && group.need(Level::Read).is_some() {
            self.0 |= group.bit(Level::Read);
        }
        self
    }

    pub fn has(self, group: Group, level: Level) -> bool {
        self.0 & group.bit(level) != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The names as given, or the first that is none.
    pub fn parse<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<Self, String> {
        let mut g = Grants::default();
        for n in names {
            let (group, level) = parse_one(n).ok_or_else(|| n.to_string())?;
            g = g.with(group, level);
        }
        Ok(g)
    }

    /// As the database keeps them. A name this FinStats does not know opens nothing, and is no reason to refuse the rest.
    pub fn stored(raw: &str) -> Self {
        let names: Vec<String> = serde_json::from_str(raw).unwrap_or_default();
        names.iter().filter_map(|n| parse_one(n)).fold(Grants::default(), |g, (group, level)| g.with(group, level))
    }

    /// Each group at its highest level, in the selector's order.
    pub fn rows(self) -> Vec<(Group, Level)> {
        Group::ALL.into_iter().filter_map(|g| [Level::Edit, Level::Read].into_iter().find(|l| self.has(g, *l)).map(|l| (g, l))).collect()
    }

    pub fn names(self) -> Vec<String> {
        self.rows().into_iter().map(|(g, l)| name(g, l)).collect()
    }

    /// Nothing but the calendar feed: the one key that may stand in an address, which every log on the way keeps.
    pub fn is_calendar_alone(self) -> bool {
        self == Grants::default().with(Group::Calendar, Level::Read)
    }
}

/// Whether somebody who holds `perms` has what `need` says: they may give a key it, and what a key was given of it works.
pub fn holds(need: &Need, is_admin: bool, perms: Perms) -> bool {
    (!need.admin || is_admin) && need.perms.within(perms)
}


/// What a key carries on a request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyGrant {
    pub can: Grants,
    /// Everybody's data, where its maker may see it; else the maker's own alone.
    pub everyone: bool,
}

impl KeyGrant {
    /// Every permission there is, for everybody's data: for the tests of what even that may not do.
    #[cfg(test)]
    pub fn everything() -> KeyGrant {
        let all = Group::ALL.into_iter().flat_map(|g| g.levels().map(move |l| (g, l)));
        KeyGrant { can: all.fold(Grants::default(), |c, (g, l)| c.with(g, l)), everyone: true }
    }

    /// What a request with this key may see and do: its maker's permissions, less everything the key was not given.
    ///
    /// Some of them colour answers on many pages (an address beside a play, a file's path on a title's page), and are
    /// there only with the group that is about them. The rest belong to the route asked for (`here`): settings are read
    /// with `manage`, and a key that may read them does not thereby manage anything elsewhere. `see_everyone` comes from
    /// whose data the key was made for, never from a route.
    pub fn narrow(self, maker: Perms, here: Option<Group>) -> Perms {
        let mut p = Perms {
            see_everyone: self.everyone,
            see_network: self.can.has(Group::Addresses, Level::Read),
            see_server: self.can.has(Group::Server, Level::Read),
            see_downloads: self.can.has(Group::Downloads, Level::Read),
            notify: self.can.has(Group::Notifications, Level::Read),
            manage: false,
        };
        if let Some(group) = here {
            for need in group.levels().filter(|l| self.can.has(group, *l)).filter_map(|l| group.need(l)) {
                p.see_network |= need.perms.see_network;
                p.see_server |= need.perms.see_server;
                p.manage |= need.perms.manage;
            }
        }
        p.and(maker)
    }

    /// What of this its maker still holds: what works now.
    pub fn held_by(self, is_admin: bool, maker: Perms) -> KeyGrant {
        let works = |g: &Group, l: &Level| g.need(*l).is_some_and(|n| holds(&n, is_admin, maker));
        let can = Group::ALL
            .into_iter()
            .flat_map(|g| g.levels().map(move |l| (g, l)))
            .filter(|(g, l)| self.can.has(*g, *l) && works(g, l))
            .fold(Grants::default(), |c, (g, l)| c.with(g, l));
        KeyGrant { can, everyone: self.everyone && maker.see_everyone }
    }

    /// What of this its maker no longer holds, as the API names it, so it opens nothing.
    pub fn lost(self, is_admin: bool, maker: Perms) -> Vec<String> {
        let now = self.held_by(is_admin, maker);
        let mut out: Vec<String> = self.can.rows().into_iter().filter(|(g, l)| !now.can.has(*g, *l)).map(|(g, l)| name(g, l)).collect();
        if self.everyone && !now.everyone {
            out.push(people(true).into());
        }
        out
    }
}

// ---------------------------------------------------------------- routes

/// What a route takes from a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    /// Answers without an account, or is how one signs in: no credential is read.
    Open,
    /// Any key that works: what it says is the same to everybody, or about the key itself.
    AnyKey,
    One(Group, Level),
    /// One of these is enough (a poster from Sonarr stands in three lists).
    Either(&'static [Group]),
    /// Never a key: what it does would outlive one.
    Session,
}

pub struct Route {
    pub method: &'static str,
    /// As the router has it, under `/api`.
    pub path: &'static str,
    pub takes: Takes,
    /// What it answers, for the API's description of itself.
    pub what: &'static str,
}

const fn r(method: &'static str, path: &'static str, takes: Takes, what: &'static str) -> Route {
    Route { method, path, takes, what }
}
const fn read(group: Group) -> Takes {
    Takes::One(group, Level::Read)
}
const fn edit(group: Group) -> Takes {
    Takes::One(group, Level::Edit)
}

/// Every route under `/api`, and what a key needs for it.
pub const ROUTES: &[Route] = &[
    r("GET", "/status", Takes::Open, "Whether FinStats is set up, its version and how it listens to Jellyfin"),
    r("POST", "/setup/test", Takes::Open, "Try a Jellyfin address during setup"),
    r("POST", "/setup", Takes::Open, "Finish setup"),
    r("POST", "/auth/login", Takes::Open, "Sign in"),
    r("GET", "/auth/quick-connect", Takes::Open, "Whether Jellyfin offers Quick Connect"),
    r("POST", "/auth/quick-connect", Takes::Open, "Get a code to approve in Jellyfin"),
    r("POST", "/auth/quick-connect/{id}", Takes::Open, "Whether the code is approved yet; then it signs in"),
    r("DELETE", "/auth/quick-connect/{id}", Takes::Open, "Give up a code"),
    r("POST", "/auth/logout", Takes::Open, "Sign out"),
    r("GET", "/auth/me", Takes::AnyKey, "Who the request is from, and what they may do"),
    r("GET", "/keys/verify", Takes::AnyKey, "What the key sent with the request may do"),
    r("GET", "/openapi.json", Takes::AnyKey, "This description"),
    r("GET", "/changelog", Takes::AnyKey, "The patch notes"),
    r("GET", "/licenses", Takes::AnyKey, "The licences of what FinStats is built with"),
    r("GET", "/live", Takes::Either(&[Group::NowPlaying, Group::Statistics, Group::Downloads]), "A WebSocket that pushes what is playing, the downloads and the totals"),
    // Watching
    r("GET", "/now-playing", read(Group::NowPlaying), "What is playing now"),
    r("GET", "/activity", read(Group::Activity), "The plays, a page at a time"),
    r("GET", "/activity/{id}", read(Group::Activity), "One play with its timeline"),
    r("PUT", "/activity/{id}", edit(Group::Activity), "Move a play to the trash, or take it back"),
    r("GET", "/users/{id}/timeline", read(Group::Activity), "One person's plays as a timeline"),
    r("GET", "/summary", read(Group::Statistics), "Today's figures"),
    r("GET", "/stats/overview", read(Group::Statistics), "Plays and watch time over a period"),
    r("GET", "/stats/top", read(Group::Statistics), "The most watched titles, people, devices and more"),
    r("GET", "/stats/heatmap", read(Group::Statistics), "Watch time by weekday and hour"),
    r("GET", "/stats/playback", read(Group::Statistics), "How plays were played: direct, transcoded, and why"),
    r("GET", "/stats/insights", read(Group::Statistics), "Where viewers stop, and what streams at once"),
    r("GET", "/stats/split", read(Group::Statistics), "Plays by one thing, split by another"),
    r("GET", "/stats/spans", read(Group::Statistics), "The figures of a profile over four periods"),
    r("GET", "/stats/files", read(Group::Statistics), "What the files that were played look like"),
    r("GET", "/stats/groups", read(Group::Statistics), "Who watched together"),
    r("GET", "/users", read(Group::Statistics), "The people, with their totals"),
    r("GET", "/users/{id}", read(Group::Statistics), "One person's figures"),
    r("GET", "/users/{id}/shows", read(Group::Statistics), "How far somebody is in their shows"),
    r("GET", "/recap", read(Group::Recap), "A year in review"),
    r("GET", "/recap/cards/{chapter}", read(Group::Recap), "One of the year's cards, as a picture"),
    r("GET", "/recap/cards.zip", read(Group::Recap), "All of the year's cards"),
    // Library
    r("GET", "/libraries", read(Group::Library), "The libraries"),
    r("GET", "/libraries/{id}", read(Group::Library), "One library"),
    r("GET", "/libraries/{id}/titles", read(Group::Library), "Everything in a library, a page at a time"),
    r("GET", "/library/insights", read(Group::Library), "What the libraries are made of"),
    r("GET", "/library/recent", read(Group::Library), "What was added lately"),
    r("GET", "/items/{id}", read(Group::Library), "One title, with how it has been watched"),
    r("GET", "/people", read(Group::Library), "Everybody credited in the libraries"),
    r("GET", "/people/{id}", read(Group::Library), "One actor or director"),
    r("GET", "/search", read(Group::Library), "Find a title or a person"),
    r("GET", "/img/item/{id}", read(Group::Library), "A title's picture"),
    r("GET", "/theme/item/{id}", read(Group::Library), "A title's theme song"),
    r("GET", "/img/user/{id}", Takes::AnyKey, "A person's picture"),
    r("GET", "/library/missing", edit(Group::Library), "Plays whose title is gone from Jellyfin"),
    r("GET", "/library/missing/{id}/candidates", edit(Group::Library), "What such a title may be called now"),
    r("POST", "/library/locate", edit(Group::Library), "Attach plays to the title they belong to"),
    r("GET", "/library/health", read(Group::Health), "What is wrong in the libraries, counted"),
    r("GET", "/library/health/findings", read(Group::Health), "What is wrong in the libraries, one by one"),
    r("POST", "/library/health/dismiss", edit(Group::Health), "Dismiss a finding"),
    r("POST", "/library/health/undismiss", edit(Group::Health), "Bring a dismissed finding back"),
    // Pipeline
    r("GET", "/upcoming", read(Group::Upcoming), "What is coming, from Sonarr and Radarr"),
    r("GET", "/upcoming.ics", read(Group::Upcoming), "The same as a calendar file"),
    r("GET", "/calendar.ics", read(Group::Calendar), "The calendar feed"),
    r("GET", "/requests", read(Group::Requests), "The requests, from Seerr"),
    r("GET", "/requests/summary", read(Group::Requests), "The requests, counted"),
    r("GET", "/downloads", read(Group::Downloads), "What is downloading now"),
    r("GET", "/downloads/history", read(Group::Downloads), "What was downloaded"),
    r("GET", "/img/arr/{service_id}/{media_id}", Takes::Either(&[Group::Upcoming, Group::Requests, Group::Downloads]), "The poster of a title that is not in the library yet"),
    // Yours
    r("GET", "/me/watchlist", read(Group::Watchlist), "Your watchlist"),
    r("GET", "/me/watchlist/keys", read(Group::Watchlist), "Which titles are on it"),
    r("POST", "/me/watchlist", edit(Group::Watchlist), "Put a title on your watchlist"),
    r("DELETE", "/me/watchlist/{id}", edit(Group::Watchlist), "Take a title off your watchlist"),
    r("POST", "/me/seen", edit(Group::Watchlist), "Mark a title as seen, or not"),
    r("GET", "/me/recommendations", read(Group::Recommendations), "Films and shows you might like, a new draw each time"),
    r("POST", "/me/recommendations/opened", edit(Group::Recommendations), "Say that you opened a title you were shown"),
    r("GET", "/me/recommendations/why/{item_id}", read(Group::Recommendations), "Why a title is a match for you"),
    r("GET", "/me/recommendations/feedback/{item_id}", read(Group::Recommendations), "Your thumb and rating for a title"),
    r("PUT", "/me/recommendations/feedback/{item_id}", edit(Group::Recommendations), "Give a title a thumb or a rating"),
    r("GET", "/me/recommendations/blocks", read(Group::Recommendations), "What you asked never to be recommended"),
    r("POST", "/me/recommendations/blocks", edit(Group::Recommendations), "Never recommend a title or a feature"),
    r("DELETE", "/me/recommendations/blocks", edit(Group::Recommendations), "Undo a block"),
    r("GET", "/me/recommendations/blocks/preview", read(Group::Recommendations), "What a block would hide"),
    r("GET", "/me/recommendations/preferences", read(Group::Recommendations), "The features you love, like, dislike or avoid"),
    r("PUT", "/me/recommendations/preferences", edit(Group::Recommendations), "Love, like, dislike or avoid a feature"),
    r("GET", "/me/recommendations/settings", read(Group::Recommendations), "How random your recommendations are"),
    r("PUT", "/me/recommendations/settings", edit(Group::Recommendations), "Change how random they are"),
    r("GET", "/me/recommendations/features", read(Group::Recommendations), "The genres, people and more there are to prefer"),
    r("GET", "/me/appearance", read(Group::Profile), "Your look"),
    r("PUT", "/me/appearance", edit(Group::Profile), "Change your look"),
    r("PUT", "/me/welcomed", edit(Group::Profile), "Say that you have had the welcome"),
    r("GET", "/me/public-profile", read(Group::Profile), "Your public profile"),
    r("PUT", "/me/public-profile", Takes::Session, "Change or publish your public profile"),
    r("POST", "/me/public-profile/reset", Takes::Session, "Give your public profile a new link"),
    r("GET", "/notifications", read(Group::Notifications), "The notification destinations"),
    r("GET", "/notifications/history", read(Group::Notifications), "What has been sent lately"),
    r("POST", "/notifications/targets/{id}/test", edit(Group::Notifications), "Send a test to a destination"),
    r("POST", "/notifications/targets", Takes::Session, "Add a destination"),
    r("PUT", "/notifications/targets/{id}", Takes::Session, "Change a destination"),
    r("DELETE", "/notifications/targets/{id}", Takes::Session, "Remove a destination"),
    r("GET", "/keys", read(Group::Keys), "The API keys, never their secrets"),
    r("GET", "/keys/permissions", read(Group::Keys), "Every permission a key can have"),
    r("POST", "/keys", Takes::Session, "Make a key"),
    r("PUT", "/keys/{id}", Takes::Session, "Change what a key may do"),
    r("POST", "/keys/{id}/roll", Takes::Session, "Give a key a new secret"),
    r("DELETE", "/keys/{id}", Takes::Session, "Revoke a key"),
    r("POST", "/keys/templates", Takes::Session, "Keep a template of your own for keys"),
    r("DELETE", "/keys/templates/{id}", Takes::Session, "Remove one of your templates"),
    // Server
    r("GET", "/server", read(Group::Server), "The Jellyfin server, its devices and plugins"),
    r("GET", "/plugin/home", read(Group::Plugin), "Everybody's rows for the Jellyfin plugin's home screen"),
    r("POST", "/plugin/home", edit(Group::Plugin), "The same, with the seasons of the plugin's settings"),
    r("GET", "/server/capacity", read(Group::Server), "Disks, and how many streams at once"),
    r("GET", "/jellyfin/jobs", read(Group::Server), "What Jellyfin is doing now"),
    r("GET", "/events", read(Group::Server), "The server log"),
    r("GET", "/security", read(Group::Security), "Where people watch from"),
    r("GET", "/security/alerts", read(Group::Security), "The security alerts"),
    r("POST", "/security/alerts/resolve-all", Takes::Session, "Resolve every alert"),
    r("POST", "/security/alerts/{id}/resolve", Takes::Session, "Resolve an alert"),
    r("POST", "/security/alerts/{id}/reopen", edit(Group::Security), "Open an alert again"),
    r("POST", "/security/database", edit(Group::Security), "Download the location database"),
    r("GET", "/tasks", read(Group::Tasks), "The scheduled tasks and how they went"),
    r("POST", "/tasks/{id}/run", edit(Group::Tasks), "Run a task now"),
    r("PUT", "/tasks/{id}/triggers", edit(Group::Tasks), "Change when a task runs"),
    r("DELETE", "/tasks/{id}/triggers", edit(Group::Tasks), "Put a task's schedule back to the standard"),
    // Administration
    r("GET", "/settings", read(Group::Settings), "The settings"),
    r("PUT", "/settings", edit(Group::Settings), "Change settings"),
    r("POST", "/settings/public-ip", edit(Group::Settings), "Look up this network's public address"),
    r("POST", "/import/jellystat", edit(Group::Imports), "Import a Jellystat backup"),
    r("POST", "/import/streamystats", edit(Group::Imports), "Import a Streamystats backup"),
    r("GET", "/import/tautulli", read(Group::Imports), "A Tautulli import that waits to be wired"),
    r("POST", "/import/tautulli", edit(Group::Imports), "Upload a Tautulli backup"),
    r("DELETE", "/import/tautulli", edit(Group::Imports), "Give up a Tautulli import"),
    r("POST", "/import/tautulli/run", edit(Group::Imports), "Import the Tautulli backup as wired"),
    r("POST", "/import/tautulli/misplaced", edit(Group::Imports), "Titles that would land in the wrong place"),
    r("GET", "/outbound", read(Group::Connections), "Everything FinStats connects to"),
    r("GET", "/services", read(Group::Connections), "Sonarr, Radarr and Seerr, and how they are doing"),
    r("POST", "/services", Takes::Session, "Connect a service"),
    r("POST", "/services/test", Takes::Session, "Try a service's connection"),
    r("PUT", "/services/{id}", Takes::Session, "Change a service's connection"),
    r("DELETE", "/services/{id}", Takes::Session, "Disconnect a service"),
    r("GET", "/backups", read(Group::Backups), "The backups"),
    r("GET", "/backups/{name}", read(Group::Backups), "Download a backup: everybody's whole history"),
    r("POST", "/backups", edit(Group::Backups), "Make a backup"),
    r("POST", "/backups/restore", Takes::Session, "Restore an uploaded backup"),
    r("PUT", "/backups/{name}", Takes::Session, "Move a backup to the trash, or take it back"),
    r("POST", "/backups/{name}/restore", Takes::Session, "Restore a stored backup"),
    r("GET", "/audit", read(Group::Audit), "Who did what in FinStats"),
    r("GET", "/permissions", read(Group::Access), "What each person may do"),
    r("PUT", "/permissions/defaults", Takes::Session, "Change what everybody may do"),
    r("PUT", "/permissions/users/{id}", Takes::Session, "Change what one person may do"),
    r("GET", "/public-profiles", read(Group::Access), "Who has a public profile"),
    r("DELETE", "/public-profiles/{id}", Takes::Session, "Take a public profile down"),
    // Without an account: what one person published, to anyone holding the link
    r("GET", "/public/{token}", Takes::Open, "A public profile"),
    r("GET", "/public/{token}/img/{item_id}", Takes::Open, "A poster on a public profile"),
    r("GET", "/public/{token}/avatar", Takes::Open, "The picture on a public profile"),
];

/// What a route takes, by its method and the router's own path for it (with or without `/api`). A `HEAD` is its `GET`.
pub fn route(method: &str, path: &str) -> Option<&'static Route> {
    let path = path.strip_prefix("/api").unwrap_or(path);
    let method = if method == "HEAD" { "GET" } else { method };
    ROUTES.iter().find(|r| r.method == method && r.path == path)
}

/// Why a key may not have a route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The permission that would open it.
    Lacks(Group, Level),
    Session,
}

impl KeyGrant {
    /// Whether this key opens a route, and the group whose own permissions hold there.
    pub fn admit(self, takes: Takes) -> Result<Option<Group>, Refused> {
        match takes {
            Takes::AnyKey => Ok(None),
            Takes::One(group, level) if self.can.has(group, level) => Ok(Some(group)),
            Takes::One(group, level) => Err(Refused::Lacks(group, level)),
            Takes::Either(groups) if groups.iter().any(|g| self.can.has(*g, Level::Read)) => Ok(None),
            Takes::Either(groups) => Err(Refused::Lacks(groups[0], Level::Read)),
            Takes::Session | Takes::Open => Err(Refused::Session),
        }
    }
}

// ---------------------------------------------------------------- the selector

/// A key to start from.
pub struct Template {
    pub key: &'static str,
    pub rows: &'static [(Group, Level)],
    pub everyone: bool,
}

/// The templates, the everyday ones first. "Read everything" and "Everything" are worked out, not listed: every group there is.
pub const TEMPLATES: &[Template] = &[
    Template { key: "calendar", rows: &[(Group::Calendar, Level::Read)], everyone: false },
    Template {
        key: "dashboard",
        rows: &[(Group::NowPlaying, Level::Read), (Group::Statistics, Level::Read), (Group::Library, Level::Read), (Group::Upcoming, Level::Read)],
        everyone: true,
    },
    Template {
        key: "assistant",
        rows: &[
            (Group::NowPlaying, Level::Read), (Group::Activity, Level::Read), (Group::Statistics, Level::Read), (Group::Recap, Level::Read), (Group::Library, Level::Read),
            (Group::Upcoming, Level::Read), (Group::Requests, Level::Read), (Group::Watchlist, Level::Edit),
        ],
        everyone: false,
    },
    Template { key: "monitoring", rows: &[(Group::NowPlaying, Level::Read), (Group::Server, Level::Read), (Group::Health, Level::Read), (Group::Tasks, Level::Read)], everyone: true },
    Template { key: "backup", rows: &[(Group::Backups, Level::Edit)], everyone: true },
];

/// Everything there is to choose from, in the reader's language, and what of it this person may give a key.
pub fn catalogue(is_admin: bool, perms: Perms) -> Value {
    let t = |k: String| crate::i18n::t(&k, &[]);
    let may = |need: &Need| holds(need, is_admin, perms);
    let groups: Vec<Value> = Group::ALL
        .into_iter()
        .map(|g| {
            let levels: Vec<Value> = g
                .levels()
                .map(|l| {
                    let need = g.need(l).expect("a level there is");
                    json!({ "level": l.key(), "permission": name(g, l), "what": t(format!("server.grants.{}.{}", l.key(), g.key())), "grantable": may(&need), "everyone": need.everyone })
                })
                .collect();
            json!({ "key": g.key(), "label": t(format!("server.grants.group.{}", g.key())), "area": g.area().key(), "levels": levels })
        })
        .collect();
    let template = |key: &str, rows: &[(Group, Level)], everyone: bool| {
        let rows: Vec<String> = rows.iter().filter(|(g, l)| g.need(*l).is_some_and(|n| may(&n))).map(|(g, l)| name(*g, *l)).collect();
        (!rows.is_empty()).then(|| {
            json!({ "key": key, "label": t(format!("server.grants.template.{key}")), "what": t(format!("server.grants.template_what.{key}")),
                    "permissions": rows, "people": people(everyone && perms.see_everyone) })
        })
    };
    let reads: Vec<(Group, Level)> = Group::ALL.into_iter().map(|g| (g, Level::Read)).collect();
    let all: Vec<(Group, Level)> = Group::ALL.into_iter().map(|g| (g, g.levels().last().expect("a group has a level"))).collect();
    let mut templates: Vec<Value> = TEMPLATES.iter().filter_map(|x| template(x.key, x.rows, x.everyone)).collect();
    templates.extend(template("read_all", &reads, true));
    templates.extend(template("everything", &all, true));
    json!({
        "areas": Area::ALL.map(|a| json!({ "key": a.key(), "label": t(format!("server.grants.area.{}", a.key())) })),
        "groups": groups, "templates": templates, "may_everyone": perms.see_everyone,
    })
}

/// Whose data, as the API says it.
pub fn people(everyone: bool) -> &'static str {
    if everyone { "everyone" } else { "me" }
}

/// "Activity: Read", in the reader's language.
pub fn said(group: Group, level: Level) -> String {
    format!("{}: {}", crate::i18n::t(&format!("server.grants.group.{}", group.key()), &[]), crate::i18n::t(&format!("server.grants.level.{}", level.key()), &[]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(names: &[&str], everyone: bool) -> KeyGrant {
        KeyGrant { can: Grants::parse(names.iter().copied()).unwrap(), everyone }
    }

    /// The routes the router has, read from where it is written.
    fn wired() -> Vec<(String, String)> {
        let src = include_str!("api.rs");
        let from = src.find("let api = Router::new()").unwrap();
        let block = &src[from..from + src[from..].find(".fallback(").unwrap()];
        let mut out = vec![];
        for line in block.lines().filter_map(|l| l.trim().strip_prefix(".route(\"")) {
            let (path, rest) = line.split_once('"').unwrap();
            for method in ["get", "post", "put", "delete"] {
                let called = format!("{method}(");
                // `get(`, `.post(`, `routing::put(`: a method's call, not the end of a handler's name.
                let found = rest.match_indices(&called).any(|(i, _)| !rest[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_'));
                if found {
                    out.push((method.to_uppercase(), path.to_string()));
                }
            }
        }
        out
    }

    /// A route nobody gave a permission is refused to every key, which is safe and useless: adding one means saying here
    /// what it takes. And a line for a route that is gone would say the API has what it has not.
    #[test]
    fn every_route_says_what_it_takes_from_a_key() {
        let wired = wired();
        assert!(wired.len() > 100, "the router was not found: {}", wired.len());
        for (method, path) in &wired {
            assert!(route(method, path).is_some(), "{method} {path} is in the router and not in grants::ROUTES");
        }
        for r in ROUTES {
            assert!(wired.iter().any(|(m, p)| m == r.method && p == r.path), "{} {} is in grants::ROUTES and not in the router", r.method, r.path);
            assert_eq!(ROUTES.iter().filter(|o| (o.method, o.path) == (r.method, r.path)).count(), 1, "{} {} twice", r.method, r.path);
            if let Takes::One(g, l) = r.takes {
                assert!(g.need(l).is_some(), "{} {} takes {}, which nobody can be given", r.method, r.path, name(g, l));
                // Only these change nothing though they are a POST, or read what takes the right to change it.
                assert!(l == Level::Edit || r.method == "GET", "{} {} changes something with a read permission", r.method, r.path);
            }
        }
    }

    /// What is about everybody is nobody's to give who does not see everybody: a key for everybody's data is what it takes.
    #[test]
    fn what_takes_everybodys_data_takes_somebody_who_sees_it() {
        for g in Group::ALL {
            for need in g.levels().filter_map(|l| g.need(l)) {
                assert!(!need.everyone || need.admin || need.perms.see_everyone, "{}", g.key());
            }
        }
    }

    /// A permission that opens no route is a promise in the selector that nothing keeps.
    #[test]
    fn every_permission_opens_something() {
        for g in Group::ALL {
            assert!(g.levels().count() > 0, "{} has no level", g.key());
            for l in g.levels() {
                let opens = ROUTES.iter().any(|r| r.takes == Takes::One(g, l));
                assert!(opens || g == Group::Addresses, "{} opens no route", name(g, l));
            }
        }
    }

    #[test]
    fn a_permission_is_read_by_its_name_and_edit_holds_read() {
        let g = Grants::parse(["activity:edit", "server:read"]).unwrap();
        assert!(g.has(Group::Activity, Level::Read) && g.has(Group::Activity, Level::Edit) && g.has(Group::Server, Level::Read));
        assert!(!g.has(Group::Statistics, Level::Read));
        assert_eq!(g.names(), ["activity:edit", "server:read"], "each group once, at its highest");
        for bad in ["activity", "activity:write", "nothing:read", "audit:edit", "", "*", "Activity:read"] {
            assert_eq!(Grants::parse([bad]), Err(bad.to_string()));
        }
        for g in Group::ALL {
            for l in g.levels() {
                let one = Grants::default().with(g, l);
                assert_eq!(Grants::stored(&json!(one.names()).to_string()), one, "{} does not survive the database", name(g, l));
            }
        }
        assert_eq!(Grants::stored("not json"), Grants::default());
        assert_eq!(Grants::stored(r#"["later:read", "recap:read"]"#).names(), ["recap:read"], "a name from a newer version opens nothing");
    }

    #[test]
    fn a_key_opens_only_the_routes_it_was_given() {
        let k = key(&["activity:read", "calendar:read"], false);
        let admit = |m: &str, p: &str| k.admit(route(m, p).unwrap().takes);
        assert_eq!(admit("GET", "/api/activity"), Ok(Some(Group::Activity)));
        assert_eq!(admit("HEAD", "/activity"), Ok(Some(Group::Activity)));
        assert_eq!(admit("GET", "/auth/me"), Ok(None));
        assert_eq!(admit("PUT", "/activity/{id}"), Err(Refused::Lacks(Group::Activity, Level::Edit)));
        assert_eq!(admit("GET", "/stats/top"), Err(Refused::Lacks(Group::Statistics, Level::Read)));
        assert_eq!(admit("POST", "/keys"), Err(Refused::Session));
        assert_eq!(admit("GET", "/img/arr/{service_id}/{media_id}"), Err(Refused::Lacks(Group::Upcoming, Level::Read)));
        assert!(key(&["downloads:read"], false).admit(route("GET", "/img/arr/{service_id}/{media_id}").unwrap().takes).is_ok());
        assert!(route("GET", "/nowhere").is_none() && route("PATCH", "/activity").is_none());
    }

    #[test]
    fn a_key_sees_no_more_than_it_was_given_whatever_its_maker_may() {
        let narrow = |k: KeyGrant, here| k.narrow(Perms::ALL, here);
        // Only one's own, though its maker sees everybody; no address, path or download beside it.
        assert_eq!(narrow(key(&["activity:read"], false), Some(Group::Activity)), Perms::default());
        assert_eq!(narrow(key(&["activity:read"], true), Some(Group::Activity)), Perms { see_everyone: true, ..Default::default() });
        // What colours many pages comes with the group that is about it.
        assert!(narrow(key(&["activity:read", "addresses:read"], true), Some(Group::Activity)).see_network);
        assert!(narrow(key(&["library:read", "server:read"], true), Some(Group::Library)).see_server);
        assert!(!narrow(key(&["library:read", "health:read"], true), Some(Group::Library)).see_server, "Library health's right to paths is its own");
        assert!(narrow(key(&["library:read", "health:read"], true), Some(Group::Health)).see_server);
        // `manage` holds where the group that takes it does, and nowhere else.
        let k = key(&["settings:edit", "activity:read"], true);
        assert!(narrow(k, Some(Group::Settings)).manage);
        assert!(!narrow(k, Some(Group::Activity)).manage, "the trash is for activity:edit");
        assert!(narrow(key(&["activity:edit"], true), Some(Group::Activity)).manage);
        // Reading alerts is not settling them.
        assert!(!narrow(key(&["security:read"], true), Some(Group::Security)).manage);
        assert!(narrow(key(&["security:edit"], true), Some(Group::Security)).manage);
        // A group never widens whose data.
        assert!(!narrow(key(&["security:read"], false), Some(Group::Security)).see_everyone);
    }

    /// The whole selector, for somebody with no permissions: everything the key lists is worth nothing without its maker.
    #[test]
    fn a_key_never_holds_more_than_its_maker() {
        let all = KeyGrant::everything();
        for here in Group::ALL.into_iter().map(Some).chain([None]) {
            assert_eq!(all.narrow(Perms::default(), here), Perms::default(), "{here:?}");
            let manager = Perms { manage: true, ..Default::default() };
            assert!(all.narrow(manager, here).within(manager), "{here:?}");
        }
        // And a key with everything is its maker, on the routes that ask for it.
        assert_eq!(all.narrow(Perms::ALL, Some(Group::Security)), Perms::ALL);
    }

    #[test]
    fn only_a_calendar_key_may_stand_in_an_address() {
        assert!(Grants::parse(["calendar:read"]).unwrap().is_calendar_alone());
        assert!(!Grants::parse(["calendar:read", "upcoming:read"]).unwrap().is_calendar_alone());
        assert!(!Grants::default().is_calendar_alone());
    }

    #[test]
    fn the_selector_offers_what_this_person_may_give() {
        let offered = |c: &Value| -> Vec<String> {
            let all = c["groups"].as_array().unwrap().iter().flat_map(|g| g["levels"].as_array().unwrap().clone());
            all.filter(|l| l["grantable"] == true).map(|l| l["permission"].as_str().unwrap().to_string()).collect()
        };
        let nobody = catalogue(false, Perms::default());
        let may = offered(&nobody);
        assert!(may.contains(&"activity:read".into()) && may.contains(&"watchlist:edit".into()) && may.contains(&"calendar:read".into()));
        for not in ["activity:edit", "addresses:read", "downloads:read", "server:read", "security:read", "settings:read", "audit:read", "backups:read", "notifications:read"] {
            assert!(!may.contains(&not.to_string()), "{not}");
        }
        assert_eq!(nobody["may_everyone"], false);
        // A template holds only what may be given, and none is empty.
        for t in nobody["templates"].as_array().unwrap() {
            assert_eq!(t["people"], "me", "{t}");
            for p in t["permissions"].as_array().unwrap() {
                assert!(may.contains(&p.as_str().unwrap().to_string()), "{t}");
            }
        }
        assert!(!nobody["templates"].as_array().unwrap().iter().any(|t| t["key"] == "backup"));
        let manager = offered(&catalogue(false, Perms { see_everyone: true, see_network: true, see_server: true, see_downloads: true, notify: true, manage: true }));
        for not in ["audit:read", "backups:read", "backups:edit", "access:read", "connections:read"] {
            assert!(!manager.contains(&not.to_string()), "a manager is no administrator: {not}");
        }
        assert_eq!(offered(&catalogue(true, Perms::ALL)).len(), Group::ALL.into_iter().map(|g| g.levels().count()).sum::<usize>());
    }

    /// Every word of the selector is in the catalogue: `t` answers a key it does not know with the key.
    #[test]
    fn the_selector_is_in_words() {
        let c = catalogue(true, Perms::ALL);
        assert!(!c.to_string().contains("server.grants."), "{c}");
        assert_eq!(said(Group::Activity, Level::Read), "Activity: Read");
        assert!(!said(Group::Activity, Level::Edit).contains("server."));
    }
}
