# FinStats architecture

FinStats is a playback-statistics server for Jellyfin: one Rust binary (axum + tokio + bundled SQLite) with the web UI
compiled into it. It only ever *reads* from Jellyfin; the two things it writes there are its own API key, during setup, and portraits for
people who have none, when an administrator runs that job (§4.5).

This document explains how the pieces work and fit together. The item-by-item contracts (every rule, every constant and
the measured reason behind it, every owner's decision) are in [`DECISIONS.md`](DECISIONS.md), cited by section name and
number ("Collector" 4). [`CONTEXT.md`](CONTEXT.md) is the short map (layout, tables, routes, commands, known gaps); the
user-facing manual and the HTTP contract are in the docs repository (`../docs`, <https://finstats.no/>).

**Contents.** §1 The process · §2 Data flow · §3 The database (§3.1 ids that carry their server, §3.2 the update to 2.5.0 and its screen) · §4 Reading Jellyfin (§4.1 the client, §4.2 library
reads, §4.3 scheduling, §4.4 Jellyfin's jobs) · §5 Collecting plays (§5.1 two transports, §5.2 modes, §5.3 play rows) ·
§6 History from elsewhere (§6.1 the four producers, §6.2 one duplicate rule, §6.3 relink and locate) · §7 Answering
questions (§7.1 Scope, §7.2 library access, §7.3 insights, §7.4 groups, §7.5 search, §7.6 a person's pages, §7.6a recommendations, §7.7 recap,
§7.8 library health and capacity) · §8 People and credentials (§8.1 sign-in, §8.2 keys, §8.3 permissions, §8.4 public
profiles) · §9 Network and security · §10 Around Jellyfin: Pipeline · §11 Telling people (§11.1 notifications, §11.2 the
live channel) · §12 Keeping data (§12.1 backups, §12.2 the trash) · §13 Serving HTTP (§13.1 the MCP server) · §14 Languages · §15 The web UI
(§15.1 pages and data, §15.2 FinUI and FinMotion, §15.3 navigation, §15.4 Simple mode, §15.5 per-browser choices and the
welcome) · §16 Shipping · §17 Idle comparison tooling

## 1. The process

One binary, `finstats`, serving by default and taking subcommands that run once and exit (`import-jellystat`,
`import-streamystats`, `relink`, `restore`, `backup`). `main.rs` checks the data folder (`ensure_writable`,
`as_root_over`), listens, opens the database (§3; behind the update's screen when the update is a long one, §3.2), builds `AppState` (`AppState::new`) and starts the loops, each through `main::keep`, which logs a
loop that panicked and starts it again after five seconds:

| Loop | Module | Wakes on |
|---|---|---|
| collector | `collector.rs` + `socket.rs` | the socket, or its own poll timer (§5) |
| scheduler | `sync::scheduler` | once a minute, or `wake` (§4.3) |
| housekeeping | `sync.rs` | every 15 min: server name, a dropped-in GeoIP file, `services::check_all`, the audit log's age, `trash::purge` |
| Jellyfin's jobs | `jobs::run` | every `BUSY_EVERY_S` while a run is known (§4.4) |
| downloads | `downloads.rs` | 5 s / 60 s / 5 min, or its own `Notify` (§10) |
| notifications | `notify::run` | `notify_wake`, or the next retry (§11.1) |
| live channel | `live::run` | once a second while anybody listens (§11.2) |

`state.rs` holds `AppState`, shared as `App` (an `Arc`): the DB handle, the Jellyfin config, `Settings` (one JSON blob in
the `settings` table, changed only through `AppState::update_settings`), the task registry, the now-playing snapshot and
`wake`, a `Notify` the background loops select on. The HTTP server is hyper driven directly (§13).

## 2. Data flow

```
Jellyfin ──/socket push, else /Sessions 1 s / 5 s idle─▶ collector ──▶ SQLite ◀── stats / recap API ◀── embedded SPA (web/)
         ──/Users /Items /Devices /System/* (scheduler)──▶ sync ──┘        ▲
Jellystat / Streamystats backup ──▶ import ──────────────────────┘   relink (after sync/import/start-up)
Sonarr/Radarr ──calendar, history (15 min)──┐
Seerr ──requests (5 min, one row if quiet)──┼──▶ SQLite ──▶ pipeline API ◀── /pipeline
Sonarr/Radarr queues ───────────────────────┴──▶ in-memory snapshot (5 s watched / 60 s busy / 5 min empty) ──▶ /api/downloads
```

Tautulli backups enter beside the other importers (§6.1). Everything a page reads comes from SQLite or from an in-memory
snapshot; no page load makes a request to Jellyfin.

## 3. The database

Bundled SQLite in WAL mode behind an r2d2 pool; all work goes through `db.call(|conn| …)` (`spawn_blocking`). The pool's
init makes every `transaction()` IMMEDIATE and sets `journal_size_limit`. `Db::open` runs, in order:

1. `preflight`: one look at the file before the pool touches it.
2. `refuse_downgrade`: the settings key `app_version` against this binary and its migration count.
3. `back_up_before_update`: a copy of the database's own file in `<data>/pre-update-backups/` when a different version
   or pending migrations open a populated database (`copy_as_it_stands`; `VACUUM INTO` when the file cannot be had whole).
   An update that rewrites the history is first asked for the room it needs (`enough_room`).
4. `migrate`: the `MIGRATIONS` array in `db.rs`, by index against `PRAGMA user_version`, each followed in its own
   transaction by whatever code it needs (`AFTER`, `apply`).
5. Upgrade steps (`upgrade.rs`): one-time work a version needs that is not a table change, recorded by name in
   `upgrade_steps`.

History lives in `playbacks` (one row per play, from any of four producers, §6.1) and `playback_events` (the timeline of
plays FinStats saw itself). Every reading of history goes through the view `visible_playbacks` (`deleted_at IS NULL`);
the table is read directly only for identity (§12.2). Contracts: "Database".

### 3.1 Ids that carry their server

Every id Jellyfin gives FinStats (a user, a title, a library, somebody credited) is kept with the number of its server
in front: `1:c41d77aa…`. The number is a row of `servers`; there is one row, and FinStats follows one Jellyfin. The id
in that form is the id everywhere inside FinStats: in every table, in the collector's memory, in the API's answers, in a
page's address. Three functions in `ids.rs` are the only places the form changes:

| Where | Function | What it does |
|---|---|---|
| an id arrives: a Jellyfin answer or socket message, an import file, Seerr, a backup from before 2.5.0 | `stored`, `from_first` | normalises it and puts the server it arrived from in front; only that server's own number counts as already there, another number in front is part of the sender's id ("Servers" 10) |
| somebody asks about an id: a path, a query, a body, an MCP argument | `asked` | normalises it; a server it names is kept as written (one that is not followed has nothing under it), and an id without a server is the first server's, so what was written against 2.4 still works |
| FinStats talks to Jellyfin: a request, a picture, a link to its web UI | `bare` | takes the server off |

A stand-in for an imported Plex title has colons of its own (`plex:12:<mark>`), so "has a server" is digits and a colon
at the start, nothing looser. Some strings hold an id as a part (a restored play's import id, an alert's and a
notification's key, a finding's key, an audit entry's target); `servers.rs` has one rule for each, used by the update
(next) and, row by row, by a restore of a backup from before 2.5.0 (§12.1). Contracts: "Servers".

### 3.2 The update to 2.5.0, and its screen

Migration 47 makes `servers` and then runs `servers::file_under` in the same transaction: every id written before gets
`1:` in front. It is unconditional and all or nothing. In order:

1. The plays, which are nearly all of a database. The six indexes over their ids are dropped, the rows are rewritten a
   stretch of 20,000 at a time (so there is something to report), and the indexes are built again as their migrations
   wrote them. Before that the file is read through once in order when it fits in memory, since dropping an index reads
   it page by page in no order a disk likes; an index is sorted in memory when that fits and beside the database when
   it does not.
2. Every other plain id column (`ID_COLUMNS`), a table at a time, and the strings with an id inside (`PARTS`).
3. A last look: as many plays as before, as many rewritten as there are, and no id outside its server's.

Four million plays (5 GB) took about a minute on a fast disk with nothing in memory, read the file once and wrote a
little over twice its size ("Database" 17 to 23 have each measurement).

`main::serve` listens before it opens the database. When `db::pending_rewrite` says this rewrite is due, `update.rs`
serves on that listener while `Db::open_reporting` runs on a blocking thread: every address answers with `update.html`,
`/api/update` says where the update is (`Screen`, fed by the same reports that are logged), and the rest of the API is
503. The page (`ui/src/update.ts`) asks twice a second and loads its address again when FinStats itself answers
`/api/status`; `serve` stops the screen only when the real router is about to take the listener. An update that stops
keeps the screen up with why and a *Try again*. Contracts: "Update screen".

## 4. Reading Jellyfin

### 4.1 The client

`jellyfin.rs` asks every request in PascalCase and with compression; an id it is handed loses its server on the way out (`ids::bare`), and one it hands back gets it (`ids::from_first`, §3.1). Jellyfin's
WebSocket (`socket.rs`) cannot ask for PascalCase and re-cases keys itself. Contracts: "Jellyfin client".

### 4.2 Library reads

`sync_libraries` reads each library through `items_page` (twice: every item, then cast and crew of films and shows into
`item_people`), stores items, marks what the read did not return `removed` (behind `sync::trustworthy_removal`) and then
runs the derivations that depend on the library, in this order: `sync::backfill_playbacks` (library ids, runtimes,
season/episode numbers, the imported rows' item types), `relink` (§6.3), `pipeline::link`, `watchlist::resolve`; Library
health and Capacity recompute beside it, never inside (§7.8). `sync_changes` (metadata changes) reads what Jellyfin saved
since the last look, items and people, without removing anything. The users read (`sync_users`) stores users, their
Jellyfin policies (§7.2) and who was removed. All seven paged reads go through `sync::Pages` to stop
when a page brings no new id, with a fresh set per query. Contracts: "Library reads", "Pictures", "Track languages".

### 4.3 Scheduling

Every job that runs by itself (`sync_users`, `sync_libraries`, `sync_events`, `sync_server`, `sync_userdata`,
`sync_changes`, `backup`, `geoip`, the Pipeline reads) carries triggers like Jellyfin's scheduled tasks (daily, weekly,
interval, start-up, and after Jellyfin's library scan), kept in `Settings::schedules` or falling back to `defaults`. The
scheduler looks once a minute or on `wake`, and `schedule::due` alone decides. When each job last finished is in
`task_runs`. Every job can also be run by hand (`api::RUNNABLE`). Settings → Tasks shows and edits it. Contracts:
"Scheduling".

### 4.4 Jellyfin's jobs

`jobs.rs` reads Jellyfin's scheduled tasks for the Server page: what each does (`explain`), when it runs next
(`schedule`), and for a run in progress how long is left (`eta_s`, from watching the percentage move). Fed by lists
FinStats already reads (`jobs::observe`) and by `jobs::run` while a run is known. Contracts: "Jellyfin's jobs".

### 4.5 The one job that writes to Jellyfin

`portraits.rs` (2.4.0) mends a Jellyfin that never attached pictures to people it saved long ago. Started by hand by an
administrator (`people_images`, in `api::ADMIN_RUNS`, never scheduled), it walks `portraits::missing` (people in the
library with no portrait, most-credited first) and for each asks `/Items/{id}/RemoteImages`: the first web address there
is downloaded onto the person (`POST …/RemoteImages/Download`). Where none is listed (the bug: TheTVDB has the picture,
but only the Identify search shows it), the person is searched for by name (`POST /Items/RemoteSearch/Person`) and the
picture of a result with one of their own provider ids is downloaded the same way. It then starts `sync_changes`, which brings the new tags back as any portrait
replaced in Jellyfin comes back. Contracts: "Jellyfin client" 8.

## 5. Collecting plays

### 5.1 Two transports, one collector

The session list arrives by asking (`GET /Sessions`) or by being told (Jellyfin's `/socket`, `SessionsStart`). `tick()`
handles one list without knowing which. The socket is always spawned; there is no setting.

### 5.2 Modes

`collector::Decide::see` reads each list and chooses: poll at `active_interval_s` while anything runs (the sharpness of a
pause or seek is the gap between sightings), listen on the socket while nothing is loaded or everything has been paused
for a few readings. The subscription follows `should_subscribe`; a safety net (`Net`) reads `/Sessions` once after
silence; every `/Sessions` read in the process takes a slot from one gate (`sessions_slot`). `Pass` bundles `Decide`,
`Net` and the subscription, and `run()` goes through it. What the collector is doing is published on `/api/status`
(`session_mode`, socket flags, poll interval, reads a minute), and `disagrees()` checks it against the rules.

### 5.3 Play rows

A play gets a row the moment it is first seen (`active = 1`), is refreshed every 30 s, counts un-paused time only
(`attribute()`), merges a restart within `merge_window_s`, and diffs consecutive sightings into `playback_events`. When
it vanishes it is closed and its title regrouped (`groups::detect`, §7.4). Contracts: "Collector", "Play rows".

## 6. History from elsewhere

### 6.1 The four producers

`playback.rs::PlayRecord` and `media.rs` (stream and transcode extraction, labels, `effective_play_method`) are shared by
the collector and three importers, so every source writes identical columns: Jellystat (`import.rs`), Streamystats
(`streamystats.rs`), Tautulli (`tautulli.rs`, Plex's history, through a wiring board that maps Plex users to Jellyfin
users). A restore of FinStats' own backup (§12.1) writes the same rows. A fifth tracker is a reader, not new
architecture. All go through `PlayRecord::insert_imported`, one history writer at a time (`api::Running`), and end in
`import::finalize` (backfill, relink, groups). Contracts: "Jellystat import", "Streamystats import", "Tautulli import",
"Imports".

### 6.2 One duplicate rule

`playback::already_recorded` decides whether a play is already in the history, for every importer and the restore:
its own `source_id`, else the same person and item with one of the play's two ends close enough. Contracts: "Duplicate rule".

### 6.3 Relink and locate

Jellyfin ids derive from file paths, so a renamed file orphans its plays. `relink::relink_orphans` (at start-up, after
every library read and import) re-attaches orphans by rules that never guess, moving plays through `move_plays`, which
re-applies the duplicate rule. What no rule finds is listed in Settings → Unlinked media (`locate.rs`), where the owner
picks; the choice is kept in `located` and consulted first next time. Contracts: "Relink", "Locate".

## 7. Answering questions

### 7.1 Scope

Every stats query goes through `Scope` → `Cond` (`stats.rs`): the time window, user and library filters, `min_play_s`,
whose rows the caller may see, and what of the library they may see. `row_json` maps SQL rows to JSON by column name.
Independent queries for one page run side by side (`stats::resolved`, then `apart` under `tokio::try_join!`). Contracts:
"Stats layer".

### 7.2 Library access

`access.rs` gives each person what Jellyfin lets them see: the libraries in their policy and, inside them, the titles
Jellyfin lists for them (`sync::read_visible` → `visible_items`). `Scope` carries it (`access`, `viewer`). History is not
narrowed. Contracts: "Library access".

### 7.3 Playback insights

Where a title loses its viewers, from where each play stopped (`playback::STOP_S`), rewinds and subtitle switch-ons
(from events), and the files list (`GET /api/stats/files`). Contracts: "Playback insights".

### 7.4 Groups

`groups.rs` infers watching together (Jellyfin exposes no SyncPlay groups): plays of one title by several people that
start together, or end together at the same place, and overlap. `detect` writes `playbacks.group_id`; the fold
(`sessions_for` → `fold_sessions` → `pairs`, `per_bucket`, `people_shares`) feeds `/together`, the recap and
`GET /api/stats/groups`; `mark_live` does the same for streams playing now. Contracts: "Groups".

### 7.5 Search

`fuzzy.rs` scores every title and person in Rust (`/api/search`); Activity and the server log filter in SQL, word by
word. Contracts: "Search".

### 7.6 A person's pages

`profile.rs` (show progress, "seen", streaks), `timeline.rs` (one person's plays folded into stops), `watchlist.rs`
(their own list, worked out at read time), `browse.rs` (a library's titles, and everybody credited in the libraries: `/people`), `recent.rs` (the dashboard's Recently added).
Contracts: "Profiles", "Watchlist", "Timeline", "Browse", "Recently added".

### 7.6a Recommendations

`recommend/` gives each person films and shows they might like, from their own history, as points per title. Films and
shows are two domains with a shared core: each has its own taste, base rates and weights, and they never share a list.

```
visible_playbacks, user_items, manual_seen, watchlist, rec_feedback, rec_preferences, rec_blocks
        │ build::read (one Snapshot)
        ▼
signals: a strength per (person, title)   features: a title as weighted kind:value features (tags, franchise too)
        │                                         │
        └────────────► taste: per-feature affinity (enjoyment + seeking, long + current horizon,
                              the other domain filling gaps, preferences added)
                                  │
                                  ▼
                        score: points per unwatched title (bounded per kind) ──► rec_scores
                                                                                  │
   /api/me/recommendations ◄── serve::draw (blocks, access, filter, fatigue, pick) ◄┘
```

`recommend::run` looks once a minute (or at once when a person's thumb, block or preference wakes it) at a fingerprint of
everything the scores come from, and works all of them out again when it changed, or once a day. The library is small
enough that there is nothing incremental to get wrong. A draw computes nothing: it filters the stored scores (what the
person may see, never what they blocked, a feature if asked), turns them into standard scores, takes off fatigue (shown
lately and not opened) and draws with Gumbel noise at the person's temperature, a wildcard share from further down;
three or more of one Jellyfin collection among the best matches are drawn as one card. What a person watched is scored
too (`seen`) and drawn only when they ask. With `best=1` the draw is their best matches in order instead, nothing
drawn and nothing remembered as shown; every title carries `match`, its place among what they have not watched as 0 to
100, and `/why/{item_id}` says what made it (`serve::why`, from the `because` stored with each score).
`/api/plugin/home` (`export::home`, a Jellyfin administrator's key) is everybody's picks at once for the Jellyfin
plugin's rows on the web client's home screen: picked for you (a few draws of each domain, not remembered as shown),
new for you, newest, favourite genres, next in a franchise, best matches, trending (`trending`: TMDB's weekly list
from a TMDB or Seerr connection, kept in memory for 6 hours, matched by TMDB id), and the seasons the plugin posts
(genres or tags each; the plugin shows each only between its dates). The plugin orders and picks among them. Each
row's title comes in every language FinStats speaks (`titles`), and the plugin shows each person their web client's.
`eval::backtest` hides each person's last titles and reports where the engine, popularity and the rating would have put
them; its numbers set the defaults. The page is `/for-you` (`pages/foryou.tsx`), which only draws and says what the
person told it. Contracts: "Recommendations".

### 7.7 Recap

`recap.rs` builds one person's year (or the server's, `server_edition`); `story.rs` draws its cards from a typed copy
(`StoryYear`); `whose_year` decides whose year a caller may see. Contracts: "Recap".

"Play your year" (2.4.0) plays the same year full screen in the browser. `recap::year_in` adds `play`
(`recap_play::build`, over the window `build_in` read the recap in) when the page asks (`with_play`), for the app only: a published
profile reads `recap::build`, never `play`. `play_for` blanks an actor card's place among viewers without `see_everyone`,
as `rank_for` does the rank. The page (`ui/src/recap/story.tsx`) is a list of scenes, each a
component (`recap/scenes/`), over one WebGL backdrop; nothing advances on a timer. Its sound (`sound.ts`) is an `<audio>` element on
`/api/theme/item/{id}` routed into the Web Audio graph that also makes the pad and the ticks, so one gain sets how loud it all is (squared, as an ear hears it; kept per browser beside whether it is muted) and a
title without a theme song (a 404) falls back to the pad. The pack (`pack.ts`) lends the first actor slide's own card to
its fan and deals that element back into the slot, so nothing is swapped on screen.

### 7.8 Library health and capacity

`health.rs` (Server → Library health) lints the library with pure rules over `Item` rows; `capacity.rs` (Server →
Capacity) works out whether the server will cope, from the plays and the disks Jellyfin names. Both are computed after a
library read (and after a metadata look or a server read respectively), stored, and only read by the pages. Findings are
dismissed in `health_dismissed`. Contracts: "Library health", "Capacity".

## 8. People and credentials

### 8.1 Sign-in

`auth.rs` forwards a sign-in to Jellyfin's `AuthenticateByName`, logs that Jellyfin session out at once and mints its own
opaque session (stored hashed, HttpOnly SameSite=Lax cookie). Until FinStats is set up, the wizard needs a one-time code
from the log. A limiter guards sign-ins; a name that may not use FinStats is never put to Jellyfin.

`quick_connect.rs` is the other way in, Jellyfin's Quick Connect: the sign-in page asks for a six-digit code
(`POST /auth/quick-connect`), the person types it where they are signed in to Jellyfin, and the page's question every two
seconds (`POST /auth/quick-connect/{id}`) finds it approved. `QuickConnect` (in `AppState`, memory only) holds an
`Attempt` per code: Jellyfin's secret, the hash of the cookie of the browser that began it, when Jellyfin was last asked.
`Held` puts its place right when a request is dropped half-way. Both ways end in `auth::let_in`. Contracts: "Auth" 34 to 40.

### 8.2 Keys

`keys.rs`: `Authorization: Bearer fs_…` keys, stored as sha256, shown once. `auth::resolve` reads the header first, else
the cookie; both end in the same `AuthUser`, resolved against the live user row and grants (`effective`).

What a key may do is `grants.rs`: the groups and their levels (`Group`, `Level`), what its maker must hold to give each
(`Need`), and `ROUTES`, the table of every route and what it takes. `auth::resolve_key_in` is the whole of how a key is
judged, in this order: does it exist, live, and is its maker still let in (401); may it be used from here
(`addresses::Filter`, 403 and a `key_refused` audit row); does it open this route (`KeyGrant::admit`, 403 naming the
permission); and then `KeyGrant::narrow` cuts its maker's permissions to the key's, so handlers go on asking `perms` as for a
session. `AuthUser::opens`, `admin_of_everyone` and `sees_connections` are for what `perms` cannot say. The live channel
knocks on its own door the same way each time it looks again. `GET /api/openapi.json` (`openapi.rs`) is the table written
out. Contracts: "API permissions", "Auth".

### 8.3 Permissions

`AuthUser.perms` (`see_everyone`, `see_network`, `see_server`, `see_downloads`, `notify`, `manage`) is rebuilt every request
from `user_permissions` ∪ `Settings.default_permissions`; `sign_in` gates access; Jellyfin administrators get `Perms::ALL`.
Extractors: `AuthUser`, `ServerViewer`, `DownloadsViewer`, `Manager`, `JellyfinAdmin`, `Changer`. The UI mirrors it with `can('perm')`, which
is cosmetic. `audit.rs` records FinStats' own write paths. Contracts: "Auth", "Permissions", "Audit".

### 8.4 Public profiles

`public.rs`, `card.rs`, `/u/:token`: the one read without an account, built from one person's id into typed structs, a
day late, cards rasterised with resvg. Contracts: "Public profiles".

## 9. Network and security

`network.rs` decides local or remote (`network::classify`): a private range, or one of the household's addresses
(`home_addresses`, its public address looked up once). `geo.rs` places addresses from a MaxMind-format database on disk
(`ip_locations`); `security.rs` finds impossible travel and new places in one person's history (`detect`), and bursts of
failed sign-ins in Jellyfin's activity log. `/security` draws them on a hand-drawn map (`world-map.tsx`). Contracts:
"Local and remote", "Security".

## 10. Around Jellyfin: Pipeline

`services.rs` keeps connections to Sonarr, Radarr and Seerr (several of a kind). `arr.rs` reads calendars and history,
`seerr.rs` requests, `pipeline.rs` puts them together for `/pipeline` and the calendar feed (`ical.rs`). `downloads.rs`
is the only live part: Sonarr's and Radarr's queues, folded into downloads and kept in memory. Download clients are not
connected; their queues come through Sonarr and Radarr. `outbound.rs` lists every destination FinStats can reach.
Contracts: "Pipeline", "Outbound connections".

## 11. Telling people

### 11.1 Notifications

The only thing FinStats sends. An event is raised once where the thing is noticed (`raise_in`, deduplicated); delivery is
a row per destination with its own retries (`notify::run`). `message` decides what may be said; `wanted_by` who may be
told; `channels.rs` holds every payload (nine kinds of destination, mail in `mail.rs`). Contracts: "Notifications".

Key and notification destination creation count and insert within one IMMEDIATE transaction to enforce their caps under concurrent requests.

### 11.2 The live channel

`live.rs` / `live.ts` / `GET /api/live`: one WebSocket per tab carrying `now_playing`, `downloads` and `summary` when they
change, each built by the same function the GET calls, for the connection's person. Page loads stay HTTP; without the
socket the pages poll as before (`follow`). Contracts: "Live channel".

## 12. Keeping data

### 12.1 Backups

`backup.rs`: gzip JSON Lines, one row per line tagged with its table, matched by column name both ways, of the tables in
`backup::TABLES`. A restore reads the whole file, then merges a batch at a time. The first line says the format: 2 since
2.5.0, whose ids carry their server; a row of a format 1 file gets the first server as it is read (§3.1). Pre-update
snapshots (§3) are a separate, whole-database copy. Export reserves an exclusive part under a free UTC name, searching the current second and up to 1,023 earlier seconds
on collisions; cleanup touches only the reserved part until placement takes ownership. Placement and
undo-delete use atomic no-replace hard links, failing safely if the filesystem does not support them. Contracts: "Backups".

### 12.2 The trash

`trash.rs`: a deleted play (`playbacks.deleted_at`) or backup (moved to `backups/deleted/`) waits `trash::KEEP_S` (30
days) before `trash::purge` removes it. Contracts: "Trash".

## 13. Serving HTTP

`main.rs::serve_http` drives hyper directly with timers (head, body rate, writes), a connection cap and a share per address. `api.rs` builds the routes, the Origin
check on writes and `harden`'s headers; the response compression layer skips what is already compressed and the UI's
files are gzipped once (`gzipped`). Pictures go through `artwork.rs`. Contracts: "HTTP server".

### 13.1 The MCP server

`POST /mcp`, at the root, is the API for an AI assistant. `mcp.rs` is the door and the protocol: `endpoint` judges the
`Origin`, the method and the key, reads the body, and `read` turns it into what was asked (`Post`: one request, a batch, or
nothing that takes an answer) in one of four versions; `answer` dispatches `initialize`, `server/discover`, `ping`,
`tools/list` and `tools/call`. Nothing is kept between two requests but the count of a key's calls in its minute.

`api::router` builds the API's router twice: once nested for the world, and once as `mcp::Api`, which a tool calls through
`tower_service` without a connection between. `mcp::Door` is what goes along: the request's headers, less the cookie, the
`Origin` and what describes the body, and the peer's address.

`mcp_tools.rs` is the table of tools (`TOOLS`): name, description, arguments, and the routes each uses, from which come
`tools/list`, the JSON schema, the check of what a call was given and who is told of the tool. `Call::answer` asks and
picks. `mcp_plain::plain` then goes over the whole answer by field name: units, moments, nulls, and text made harmless.
Adding a tool is a row in `TOOLS`, an arm in `answer` and a row in `every_tool_answers_on_the_real_api`; the QA `mcp` stage fails until it is called there. Contracts: "MCP server".

## 14. Languages

`i18n.rs` (server) and `ui/src/lib/i18n.tsx` (browser) speak 23 languages from one JSON catalogue per BCP 47 tag in
`web/assets/i18n/`, British English the source. The browser chooses; the server answers in the language each request
carries (`i18n::middleware`, `i18n::current`). Patch notes are translated per release (`changelog/<tag>.md`). Contracts:
"Languages".

## 15. The web UI

Written in `ui/src/` as React (TypeScript and JSX), run on Preact. `ui/build.mjs` bundles it with FinUI's and FinMotion's
components into `web/assets/js/`: `main.js` and `public.js` with the chunks they share, `theme.js` and `update.js` each on
its own. It asks cargo where the two libraries are (`.linked/`), so the components in the bundle and the stylesheets the
server sends are one commit. The binary holds `web/` (`rust-embed`; read from disk in debug builds) and `build.rs` stops a
build without it; a chunk is named after its content and kept by browsers for good (`web::kept`). Nothing comes from a CDN,
fonts included.

### 15.1 Pages and data

`main.ts` → `app.tsx` or `simple/app.tsx` → `lib/boot.tsx`, which draws one tree: the router with the layout round the page,
the dialogs (`lib/dialogs.tsx`) and the toasts. `lib/router.tsx` is a History-API router (the server answers `index.html`
for any non-`/api`, non-`/assets` path); a page is a component mounted afresh at every navigation, and what it starts ends
with it (`lib/hooks.ts`). It loads through `useData` (`lib/data.tsx`, stale-while-revalidate over the view cache in
`lib/api.ts`), which `lib/prefetch.ts` fills ahead with the same loaders. `components/` is what pages share: charts drawn by
hand as SVG (`charts/`), which move from what they showed (`lib/morph.ts`), cards, tables of plays, the shell.
Settings and Server are one section at a time (`sections.tsx`). Settings → API and MCP is `keys.tsx` (the list,
the key shown once, the MCP server), `key-form.tsx` with `key-steps.tsx` (the steps that make or change a key: FinStats'
templates and one's own, an import, a form of permission rows, a summary), `key-draft.ts` (the key being made),
`key-dialogs.tsx` (exporting a key's permissions, keeping them as a template) and `key-words.ts` (a key in words, from the
server's catalogue of permissions). Contracts: "Front-end", "Settings and Server pages".

Patch notes are the one page not drawn whole. `GET /api/changelog` (`changelog.rs`) tells the newest two releases in full
and lists every version in a line each; `changelog-chunks.ts`, shared by `pages/changelog.tsx` and
`simple/pages/changelog.tsx`, draws those into a frame built from that list (the series, the list of versions, the version
bar) and asks for the rest about forty notes at a time (`?from=<version>&limit=<n>`), as the reader nears a stretch not
yet told or goes to a version in it. A page gives it two things: where a release is drawn (`place`) and where the grey
block for a stretch not told stands (`placeGap`). Contracts: "Changelog" 11 to 15.

### 15.2 FinUI and FinMotion

FinUI (`finui.rs`) is FinStats' own component library, in a repository of its own (`../finui`) and a Cargo dependency by
commit, its components bundled by `ui/build.mjs` and its styles answered by `web.rs`: `/assets/finui.css` is every component's CSS in registry order, in the look of the person's preset (`appearance.rs`).
FinMotion (`finmotion.rs`, `../finmotion`), which comes the same way, moves FinUI's components on four springs, linked
after it and drawn once by `app.tsx`. Contracts: "FinUI", "FinMotion".

### 15.3 Navigation

FinUI's `desktop-nav` and `mobile-nav` (a style each browser chooses), search in the menu or the page (FinUI `search`,
`search.tsx`), context menus from links (`menus.tsx`), Esc handled in `lib/esc.ts`. Contracts: "Navigation".

### 15.4 Simple mode

A second layout (`ui/src/simple/`, `simple.css`, `simple-tokens.css`) laid out like a classic Plex stats server, labelled
Tautulli-style, chosen per browser, loading only its own half. Contracts: "Simple mode".

### 15.5 Per-browser choices and the welcome

Theme, layout, menu style, search mode, language and date/time formats (`when.ts`) are the browser's; being welcomed
(`welcome.tsx`, `welcome.rs`, the `welcomed` table) is the person's. Contracts: "Formats and the welcome", "Theming".

## 16. Shipping

`Dockerfile` + `docker-entrypoint.sh` (fixes the data folder's owner, then drops to `PUID:PGID`).
The web UI is built in the image's build stage.
`.github/workflows/docker.yml` tests, builds amd64 and arm64 and publishes to `ghcr.io/finstats/finstats`: a branch or a
tag by its name, a pull request from a branch of the repository as `:pr-<number>` to be tried before it is merged, a
fork's pull request never. The licence
notice (`licenses.rs`, `THIRD-PARTY.json`) and the patch notes (`changelog.rs`, `CHANGELOG.md`) are compiled in.
Contracts: "Image and data folder", "Licence notice", "Changelog".

## 17. Idle comparison tooling

`tools/idle_benchmark.py` is a standalone standard-library Python command, outside the binary and its build. One agent
per target reads host-side Docker cgroup v2 counters on an already running Linux deployment. Local agents run as child
processes; SSH agents receive the same Python source as base64 in a shell-neutral quoted bootstrap, need no installed script, and exit when the
controller disconnects. Only host-local Unix-socket Docker contexts are accepted, so a remote daemon's PID cannot select
an unrelated local cgroup; its path must also match the full container ID. Counter-read timestamps are per container,
with stack endpoints represented by their mean and non-overlapping CPU windows refused. The controller samples targets concurrently, bounds collection time and reaps its processes.

Each target explicitly lists its application, worker and database containers. Before its baseline, fixed read-only
Docker exec probes discover runtime/package/database versions from known images (or an explicit `--program` kind),
retaining version/source/image provenance without arbitrary commands or raw output. Unavailable worker versions stay
unavailable; package versions are not presented as immutable release tags. A baseline and adjacent endpoints yield
CPU deltas as percent of one core; memory is the working set and anonymous bytes. Restart identity, failed reads and
missed endpoints invalidate affected intervals instead of bridging gaps; an incomplete member invalidates stack totals.
Artifacts are private raw JSONL, derived per-container and stack CSV, metadata with summary JSON, and a Markdown table
with coverage and caveats. `--scenario idle|playback` labels the operator-declared workload in raw events, summary,
output status and comparison title without generating or verifying activity. No application requests or restarts are made. Tests in `tools/test_idle_benchmark.py` use
invented counters and a fake SSH transport. Contracts: "Idle comparisons"; usage lives in the docs' contributing guide.

### 17.1 Generated playback scenarios

`tools/playback_benchmark.py` provisions only new containers from explicitly cached images, with scratch mounts, a
run-specific ownership label, CPU/memory/PID limits and an internal Docker network. A loopback HTTP forwarder reaches
only its own Jellyfin container because Docker does not publish internal-network ports. It bootstraps a generated user
and one movie library, waits for FinStats to read it, then starts one to four local ffmpeg decoders fetching the generated
H.264/AAC movie over actual HTTP. Positions are decoder output, not an assumed wall-clock playhead. The workload reports
start/progress, suspends and resumes the decoders with matching pause/resume reports, stops them and leaves two intervals
for the collectors to settle. Multiple supplied FinStats images share the same disposable Jellyfin concurrently.

The resource sampler measures tracker cgroups only, with all raw evidence retained. Scenario artifacts separately record
media hashes, limits, phase timing, decoder progress, lifecycle events and aggregate history checks against the scratch
SQLite databases. A scenario is complete only when decoding, the phase sequence, resource coverage and each tracker's
closed play and lifecycle events are confirmed. Cleanup checks the immutable IDs and ownership labels before removing
only resources this run created; scratch credentials and databases are removed. Scoped TERM/HUP handlers follow the same interruption path; cleanup failures
retain a final scenario status and the scratch location. Startup requires complete server identity before and after
setup, required object responses are validated, and a refresh after the startup scan becomes idle ensures the new
library is included rather than coalesced into an older scan. Docker credentials use a temporary private env file, while the
local ffmpeg arguments contain only this run's short-lived test token. No existing Jellyfin URL or tracker is
accepted, no image is pulled automatically and no production playback is generated. This is a tiny-library DirectPlay
workload, not a transcode or production scaling claim. Usage lives in the docs' contributing guide.

### 17.2 The public README graph

`tools/make-benchmark-chart.py` reads only `.github/idle-benchmark.json` and `.github/playback-benchmark.json`, sanitized
projections of reviewed complete runs. Raw host samples and private media names stay private. Public format 2 requires
complete coverage, finite nonnegative mean/P90/peak values, observed version provenance and the tested FinStats revision.
Whole-second UTC labels allow one second of quantization against monotonic duration; original timestamps are retained.

The generator draws the owner's selected app-focused layout in one `.github/benchmark.svg` card and its accessible
README block, including current timestamps and source revision. Each app has CPU/RAM columns with paired idle/playback
rows. Both scenarios share zero-based linear axes. The full card supplies its own theme background, accessible text
separates the workloads, and differing tested revisions are refused. Solid bars are means, ticks are nearest-rank P90,
and dots are highest observed intervals/endpoints. P90 uses rank 27 of 30 valid CPU intervals and rank 28 of 31 readable
memory endpoints for a normal five-minute run. CPU peaks are ten-second averages, not instantaneous spikes. The SVG
uses light token defaults with `prefers-color-scheme` dark overrides, including older browsers without `light-dark()`.
`--check` detects stale output without rewriting it. Deployment context, package-version provenance and unverified manual
playback method remain explicit beside the graph. Derived quantile/version sidecars do not rewrite historical raw data.
