use std::path::Path;

use anyhow::{Context, Result, bail};
use r2d2_sqlite::SqliteConnectionManager;
pub use r2d2_sqlite::rusqlite;
use rusqlite::{Connection, OptionalExtension, params};

pub type Pool = r2d2::Pool<SqliteConnectionManager>;

#[derive(Clone)]
pub struct Db {
    pool: Pool,
}

pub(crate) const MIGRATIONS: &[&str] = &[
    // 1: initial schema
    r#"
    CREATE TABLE settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) WITHOUT ROWID;

    CREATE TABLE sessions (
        token_hash TEXT PRIMARY KEY,
        user_id    TEXT NOT NULL,
        user_name  TEXT NOT NULL,
        is_admin   INTEGER NOT NULL,
        created_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL,
        ip         TEXT,
        user_agent TEXT
    ) WITHOUT ROWID;

    CREATE TABLE users (
        id               TEXT PRIMARY KEY,
        name             TEXT NOT NULL,
        is_admin         INTEGER NOT NULL DEFAULT 0,
        is_disabled      INTEGER NOT NULL DEFAULT 0,
        image_tag        TEXT,
        last_login_at    INTEGER,
        last_activity_at INTEGER,
        removed          INTEGER NOT NULL DEFAULT 0,
        updated_at       INTEGER NOT NULL
    ) WITHOUT ROWID;

    CREATE TABLE libraries (
        id              TEXT PRIMARY KEY,
        name            TEXT NOT NULL,
        collection_type TEXT,
        image_tag       TEXT,
        removed         INTEGER NOT NULL DEFAULT 0,
        updated_at      INTEGER NOT NULL
    ) WITHOUT ROWID;

    CREATE TABLE items (
        id                  TEXT PRIMARY KEY,
        library_id          TEXT,
        type                TEXT NOT NULL,
        name                TEXT NOT NULL,
        series_id           TEXT,
        season_id           TEXT,
        series_name         TEXT,
        index_number        INTEGER,
        parent_index_number INTEGER,
        album               TEXT,
        album_artist        TEXT,
        runtime_s           INTEGER,
        production_year     INTEGER,
        premiere_date       TEXT,
        date_created        INTEGER,
        community_rating    REAL,
        official_rating     TEXT,
        genres              TEXT,
        overview            TEXT,
        image_tag           TEXT,
        backdrop_tag        TEXT,
        container           TEXT,
        path                TEXT,
        size_bytes          INTEGER,
        bitrate             INTEGER,
        video_codec         TEXT,
        width               INTEGER,
        height              INTEGER,
        video_range         TEXT,
        audio_codec         TEXT,
        audio_channels      INTEGER,
        removed             INTEGER NOT NULL DEFAULT 0,
        updated_at          INTEGER NOT NULL
    ) WITHOUT ROWID;
    CREATE INDEX idx_items_library ON items(library_id, type);
    CREATE INDEX idx_items_series  ON items(series_id);
    CREATE INDEX idx_items_created ON items(date_created);

    CREATE TABLE playbacks (
        id                  INTEGER PRIMARY KEY,
        source              TEXT NOT NULL,           -- 'live' | 'jellystat'
        source_id           TEXT UNIQUE,             -- de-duplication key for imports
        active              INTEGER NOT NULL DEFAULT 0,
        user_id             TEXT NOT NULL,
        user_name           TEXT NOT NULL,
        item_id             TEXT NOT NULL,
        item_name           TEXT NOT NULL,
        item_type           TEXT NOT NULL,
        series_id           TEXT,
        series_name         TEXT,
        season_id           TEXT,
        season_number       INTEGER,
        episode_number      INTEGER,
        library_id          TEXT,
        started_at          INTEGER NOT NULL,
        ended_at            INTEGER NOT NULL,
        duration_s          INTEGER NOT NULL,        -- time actually spent playing
        paused_s            INTEGER NOT NULL DEFAULT 0,
        position_s          INTEGER,
        runtime_s           INTEGER,
        client              TEXT,
        device_name         TEXT,
        device_id           TEXT,
        app_version         TEXT,
        remote_ip           TEXT,
        play_method         TEXT,
        container           TEXT,
        bitrate             INTEGER,
        video_codec         TEXT,
        width               INTEGER,
        height              INTEGER,
        video_range         TEXT,
        bit_depth           INTEGER,
        audio_codec         TEXT,
        audio_channels      INTEGER,
        audio_language      TEXT,
        subtitle_codec      TEXT,
        subtitle_language   TEXT,
        transcode           TEXT                      -- JSON, null when not transcoding
    );
    CREATE INDEX idx_pb_ended  ON playbacks(ended_at);
    CREATE INDEX idx_pb_user   ON playbacks(user_id, ended_at);
    CREATE INDEX idx_pb_item   ON playbacks(item_id, ended_at);
    CREATE INDEX idx_pb_series ON playbacks(series_id, ended_at);
    CREATE INDEX idx_pb_active ON playbacks(active) WHERE active = 1;

    CREATE TABLE devices (
        device_id    TEXT NOT NULL,
        user_id      TEXT NOT NULL,
        device_name  TEXT,
        client       TEXT,
        app_version  TEXT,
        last_ip      TEXT,
        first_seen   INTEGER NOT NULL,
        last_seen    INTEGER NOT NULL,
        PRIMARY KEY (device_id, user_id)
    ) WITHOUT ROWID;

    CREATE TABLE server_events (
        id             INTEGER PRIMARY KEY,           -- Jellyfin activity log id
        date           INTEGER NOT NULL,
        name           TEXT NOT NULL,
        overview       TEXT,
        short_overview TEXT,
        type           TEXT,
        severity       TEXT,
        user_id        TEXT,
        item_id        TEXT
    );
    CREATE INDEX idx_events_date ON server_events(date);
    "#,
    // 2: what happens *during* a play, Jellyfin's own played flags, richer item details
    r#"
    ALTER TABLE playbacks ADD COLUMN pause_count INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE playbacks ADD COLUMN seek_count INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE playbacks ADD COLUMN start_position_s INTEGER;
    ALTER TABLE playbacks ADD COLUMN is_local INTEGER;          -- NULL = unknown

    CREATE TABLE playback_events (
        id          INTEGER PRIMARY KEY,
        playback_id INTEGER NOT NULL REFERENCES playbacks(id) ON DELETE CASCADE,
        at          INTEGER NOT NULL,
        kind        TEXT NOT NULL,   -- start | pause | resume | seek | audio | subtitle | transcode | stop
        position_s  INTEGER,
        detail      TEXT
    );
    CREATE INDEX idx_pbe_playback ON playback_events(playback_id, id);

    CREATE TABLE user_items (
        user_id        TEXT NOT NULL,
        item_id        TEXT NOT NULL,
        played         INTEGER NOT NULL DEFAULT 0,
        is_favorite    INTEGER NOT NULL DEFAULT 0,
        play_count     INTEGER NOT NULL DEFAULT 0,
        last_played_at INTEGER,
        PRIMARY KEY (user_id, item_id)
    ) WITHOUT ROWID;
    CREATE INDEX idx_user_items_item ON user_items(item_id);

    ALTER TABLE items ADD COLUMN provider_ids TEXT;   -- JSON object
    ALTER TABLE items ADD COLUMN studios TEXT;        -- JSON array of names
    ALTER TABLE items ADD COLUMN bit_depth INTEGER;
    ALTER TABLE items ADD COLUMN framerate REAL;

    ALTER TABLE devices ADD COLUMN last_user_name TEXT;
    "#,
    // 3: Jellystat has no item type, so imported Live TV channels were guessed to be films.
    //     A channel is not in the library and has neither a container nor a runtime.
    r#"
    UPDATE playbacks SET item_type = 'TvChannel'
    WHERE source = 'jellystat' AND item_type = 'Movie' AND container IS NULL AND runtime_s IS NULL
      AND NOT EXISTS (SELECT 1 FROM items i WHERE i.id = playbacks.item_id);
    "#,
    // 4: re-linking renamed items looks titles up by name, once per orphaned item.
    r#"
    CREATE INDEX idx_items_type_name ON items(type, name COLLATE NOCASE);
    CREATE INDEX idx_items_series_episode ON items(series_id, parent_index_number, index_number);
    "#,
    // 5: what each non-admin user has been granted, on top of the defaults in settings
    r#"
    CREATE TABLE user_permissions (
        user_id     TEXT PRIMARY KEY,
        permissions TEXT NOT NULL,          -- JSON array of permission keys
        updated_at  INTEGER NOT NULL
    ) WITHOUT ROWID;
    "#,
    // 6: episodes a user marked as seen by hand, for what was watched while nothing was recording
    r#"
    CREATE TABLE manual_seen (
        user_id    TEXT NOT NULL,
        item_id    TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (user_id, item_id)
    ) WITHOUT ROWID;
    "#,
    // 7: group watching: plays that were watched together share a group_id (the lowest play id in it)
    r#"
    ALTER TABLE playbacks ADD COLUMN group_id INTEGER;
    CREATE INDEX idx_pb_group ON playbacks(group_id) WHERE group_id IS NOT NULL;
    CREATE INDEX idx_pb_item_start ON playbacks(item_id, started_at);
    "#,
    // 8: cast and crew of films and shows, for "most watched people" in the recap. Forgetting when
    //     the library was last read makes the next start read it once more, so people arrive without
    //     waiting for Jellyfin's next scan.
    r#"
    CREATE TABLE item_people (
        item_id   TEXT NOT NULL,
        person_id TEXT NOT NULL,
        kind      TEXT NOT NULL,            -- Actor | Director
        name      TEXT NOT NULL,
        role      TEXT,
        sort      INTEGER NOT NULL,         -- billing order within the title
        has_image INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (item_id, person_id, kind)
    ) WITHOUT ROWID;
    CREATE INDEX idx_item_people_person ON item_people(person_id, kind);
    DELETE FROM settings WHERE key = 'library_synced_at';
    "#,
    // 9: addresses that count as "at home" although they are public: this network's own public
    //     address (looked up, every one ever seen) and any the owner adds by hand
    r#"
    CREATE TABLE home_addresses (
        ip         TEXT PRIMARY KEY,
        source     TEXT NOT NULL,           -- lookup | manual
        first_seen INTEGER NOT NULL,
        last_seen  INTEGER NOT NULL
    ) WITHOUT ROWID;
    "#,
    // 10: "recently added" walks the library newest first and stops after a few dozen rows
    r#"
    CREATE INDEX idx_items_added ON items(date_created DESC) WHERE removed = 0 AND date_created IS NOT NULL;
    "#,
    // 11: where people watch from: the address of a sign-in (NULL = not looked at yet, '' = none in the
    //      text), a place per address from the local geolocation database, and what looked wrong
    r#"
    ALTER TABLE server_events ADD COLUMN remote_ip TEXT;
    CREATE INDEX idx_events_ip ON server_events(type, date) WHERE remote_ip <> '';
    CREATE INDEX idx_pb_ip ON playbacks(remote_ip) WHERE remote_ip IS NOT NULL;

    CREATE TABLE ip_locations (
        ip           TEXT PRIMARY KEY,        -- as written in playbacks / server_events
        country_code TEXT,                    -- all NULL: a public address the database does not know
        country      TEXT,
        region       TEXT,
        city         TEXT,
        latitude     REAL,
        longitude    REAL,
        timezone     TEXT,
        looked_up_at INTEGER NOT NULL
    ) WITHOUT ROWID;

    CREATE TABLE security_alerts (
        id          INTEGER PRIMARY KEY,
        kind        TEXT NOT NULL,            -- impossible_travel | new_country
        severity    TEXT NOT NULL,            -- high | medium
        user_id     TEXT NOT NULL,
        user_name   TEXT NOT NULL,
        at          INTEGER NOT NULL,         -- when it happened, not when it was noticed
        dedupe      TEXT NOT NULL UNIQUE,     -- a rescan never reports the same thing twice
        details     TEXT NOT NULL,            -- JSON
        created_at  INTEGER NOT NULL,
        resolved_at INTEGER,
        resolved_by TEXT,
        note        TEXT,
        muted       INTEGER NOT NULL DEFAULT 0 -- "these two places are fine for this person"
    );
    CREATE INDEX idx_alerts_open ON security_alerts(resolved_at, at);
    CREATE INDEX idx_alerts_user ON security_alerts(user_id, at);
    "#,
    // 12: which languages a file can be played in: every audio and subtitle track, not just the first.
    //      JSON arrays of the codes Jellyfin reports (ISO 639-2, "und" for a track without one), in track
    //      order. Filled by the library read, so forget when it last ran and it runs again now.
    r#"
    ALTER TABLE items ADD COLUMN audio_languages TEXT;
    ALTER TABLE items ADD COLUMN subtitle_languages TEXT;
    DELETE FROM settings WHERE key = 'library_synced_at';
    "#,
    // 13: connections to the services around Jellyfin (Sonarr, Radarr, Seerr, torrent clients). Their keys
    //      and passwords live here and nowhere else: never in the settings blob, never in a backup.
    //      AUTOINCREMENT: an id is never handed out twice, so rows of a deleted service cannot be adopted.
    //      `item_external` is the library's provider ids turned sideways (one id can belong to several
    //      items: the same film in an HD and a 4K library), so that a TMDB or TVDB id finds its items by index.
    r#"
    CREATE TABLE services (
        id                   INTEGER PRIMARY KEY AUTOINCREMENT,
        kind                 TEXT NOT NULL,           -- sonarr | radarr | seerr | qbittorrent | transmission | deluge
        name                 TEXT NOT NULL,
        url                  TEXT NOT NULL,
        username             TEXT,
        secret               TEXT NOT NULL,           -- API key or password
        accept_invalid_certs INTEGER NOT NULL DEFAULT 0,
        enabled              INTEGER NOT NULL DEFAULT 1,
        created_at           INTEGER NOT NULL,
        version              TEXT,
        last_ok_at           INTEGER,
        last_error           TEXT
    );

    CREATE TABLE item_external (
        item_id TEXT NOT NULL,
        source  TEXT NOT NULL,                        -- Tmdb | Tvdb | Imdb, as Jellyfin spells them
        value   TEXT NOT NULL,
        PRIMARY KEY (item_id, source)
    ) WITHOUT ROWID;
    CREATE INDEX idx_item_external ON item_external(source, value);
    "#,
    // 14: what Sonarr and Radarr expect: episodes about to air, films about to be released. One row per
    //      instance, title and kind of release; the same episode in two Sonarrs is folded when it is read.
    //      An episode has a moment (`at`, UTC). A film has a *day*: Radarr gives midnight UTC, which as a
    //      moment would be the evening before in every zone west of Greenwich.
    r#"
    CREATE TABLE upcoming (
        service_id   INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
        kind         TEXT NOT NULL,              -- episode | movie
        external_id  INTEGER NOT NULL,           -- Sonarr's episode id, Radarr's movie id
        release      TEXT NOT NULL,              -- air | cinema | digital | physical
        at           INTEGER,                    -- episodes
        day          TEXT,                       -- films: YYYY-MM-DD
        series_title TEXT,
        title        TEXT NOT NULL,
        season       INTEGER,
        episode      INTEGER,
        finale       TEXT,                       -- season | series | midseason
        year         INTEGER,
        tvdb_id      INTEGER,
        tmdb_id      INTEGER,
        imdb_id      TEXT,
        arr_media_id INTEGER NOT NULL,           -- Sonarr's series id, Radarr's movie id: where the poster is
        has_file     INTEGER NOT NULL DEFAULT 0,
        item_id      TEXT,                       -- the series or film in the library, once it is there
        PRIMARY KEY (service_id, kind, external_id, release)
    ) WITHOUT ROWID;
    CREATE INDEX idx_upcoming_at ON upcoming(at);
    CREATE INDEX idx_upcoming_day ON upcoming(day);
    "#,
    // 15: what people asked for in Seerr. Seerr purges a request when its media is removed, so a request that
    //      disappears is kept and marked (`removed_at`): "asked for 14, watched 9" should not shrink.
    //      `status` and `media_status` are Seerr's own numbers; `available_at` is worked out by FinStats.
    //      `user_id` is the Jellyfin user behind Seerr's, when Seerr says who that is; `item_id` and
    //      `arr_*` say where the poster is: in the library, or still only in Sonarr or Radarr.
    r#"
    CREATE TABLE requests (
        service_id        INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
        request_id        INTEGER NOT NULL,
        media_type        TEXT NOT NULL,             -- movie | tv
        tmdb_id           INTEGER,
        tvdb_id           INTEGER,
        imdb_id           TEXT,
        title             TEXT,                      -- NULL until it has been looked up
        year              INTEGER,
        seasons           TEXT NOT NULL DEFAULT '[]', -- JSON array of season numbers; empty for a film
        is_4k             INTEGER NOT NULL DEFAULT 0,
        status            INTEGER NOT NULL,          -- 1 pending, 2 approved, 3 declined, 4 failed, 5 completed
        media_status      INTEGER NOT NULL,          -- 1 unknown, 2 pending, 3 processing, 4 partially available, 5 available, 6+ gone
        requested_at      INTEGER NOT NULL,
        updated_at        INTEGER NOT NULL,
        media_added_at    INTEGER,                   -- Seerr's own note of when it arrived
        seen_available_at INTEGER,                   -- when finstats first saw it available
        available_at      INTEGER,
        removed_at        INTEGER,
        seerr_user_id     INTEGER,
        seerr_user_name   TEXT,
        jellyfin_user_id  TEXT,
        jellyfin_username TEXT,
        jellyfin_media_id TEXT,
        user_id           TEXT,
        item_id           TEXT,
        arr_service_id    INTEGER,
        arr_media_id      INTEGER,
        looked_up_at      INTEGER,                   -- the last attempt to find its title
        PRIMARY KEY (service_id, request_id)
    ) WITHOUT ROWID;
    CREATE INDEX idx_requests_user ON requests(user_id, requested_at);
    CREATE INDEX idx_requests_when ON requests(requested_at);
    CREATE INDEX idx_requests_item ON requests(item_id);
    "#,
    // 16: what actually came in: Sonarr's and Radarr's history, the grabbed / imported / failed events.
    //      One row per event, kept by the id the instance gave it, so reading twice changes nothing.
    r#"
    CREATE TABLE grabs (
        service_id  INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
        history_id  INTEGER NOT NULL,
        event       TEXT NOT NULL,              -- grabbed | imported | failed
        at          INTEGER NOT NULL,
        media_type  TEXT NOT NULL,              -- tv | movie
        title       TEXT,                       -- the show or film
        source      TEXT,                       -- what the release was called
        season      INTEGER,
        tvdb_id     INTEGER,
        tmdb_id     INTEGER,
        size_bytes  INTEGER,
        quality     TEXT,
        indexer     TEXT,
        protocol    TEXT,
        client      TEXT,
        download_id TEXT,
        PRIMARY KEY (service_id, history_id)
    ) WITHOUT ROWID;
    CREATE INDEX idx_grabs_at ON grabs(at);
    "#,
    // 17: clear out the `transcode` events 1.5.0 and earlier wrote every second. A play whose
    //      client settled back to direct play after transcoding had its kept record forced to
    //      "Transcode" *after* each comparison, so every reading that followed looked like a
    //      change: one event per poll, all identical, filling the Activity page. The collector no
    //      longer writes them; this drops the ones already written, keeping the first of each run
    //      so a play that really did switch back and forth still reads as it happened.
    r#"
    DELETE FROM playback_events WHERE id IN (
        SELECT id FROM (
            SELECT id, detail, LAG(detail) OVER (PARTITION BY playback_id ORDER BY at, id) AS before
            FROM playback_events WHERE kind = 'transcode'
        ) WHERE IFNULL(detail, '') = IFNULL(before, '')
    );
    "#,
    // 18: notifications: where FinStats may send what it finds, what it found, and how each sending went.
    //      `notify_targets` holds the address *and* the secret of a destination (a Discord webhook URL is
    //      itself the credential), so like `services` it never leaves this table and is never backed up.
    //      An event is written once and deduped by `dedupe`, exactly like `security_alerts`, so deriving
    //      the same thing twice adds nothing; `private` holds the addresses and coordinates a destination
    //      only gets when its owner switched "include addresses" on. Delivery is separate from the event:
    //      one row per destination, retried on its own clock, so a webhook that is down loses nothing.
    r#"
    CREATE TABLE notify_targets (
        id                   INTEGER PRIMARY KEY AUTOINCREMENT,
        kind                 TEXT NOT NULL,                -- webhook | discord | ntfy | gotify
        name                 TEXT NOT NULL,
        url                  TEXT NOT NULL,                -- never sent back to a browser
        secret               TEXT NOT NULL DEFAULT '',
        topic                TEXT,                         -- ntfy
        owner_id             TEXT REFERENCES users(id) ON DELETE CASCADE,  -- NULL = the server's own
        events               TEXT NOT NULL DEFAULT '[]',   -- JSON array of event kinds this one wants
        with_addresses       INTEGER NOT NULL DEFAULT 0,
        min_severity         TEXT NOT NULL DEFAULT 'info',
        accept_invalid_certs INTEGER NOT NULL DEFAULT 0,
        enabled              INTEGER NOT NULL DEFAULT 1,
        created_at           INTEGER NOT NULL,
        last_ok_at           INTEGER,
        last_error           TEXT
    );
    CREATE TABLE notify_events (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        kind       TEXT NOT NULL,
        severity   TEXT NOT NULL,                -- info | warn | alert
        at         INTEGER NOT NULL,             -- when the thing itself happened
        created_at INTEGER NOT NULL,             -- when finstats noticed
        dedupe     TEXT NOT NULL UNIQUE,
        user_id    TEXT,
        user_name  TEXT,
        title      TEXT NOT NULL,
        body       TEXT NOT NULL,
        link       TEXT,                         -- a path inside finstats, joined with public_url when sent
        data       TEXT NOT NULL DEFAULT '{}',   -- what any destination may be told
        private    TEXT NOT NULL DEFAULT '{}',   -- addresses and places: only with "include addresses"
        historic   INTEGER NOT NULL DEFAULT 0    -- found long after it happened: recorded, never sent
    );
    CREATE INDEX idx_notify_events_at ON notify_events(at);
    CREATE TABLE notify_deliveries (
        event_id  INTEGER NOT NULL REFERENCES notify_events(id) ON DELETE CASCADE,
        target_id INTEGER NOT NULL REFERENCES notify_targets(id) ON DELETE CASCADE,
        state     TEXT NOT NULL,                 -- queued | sent | failed
        attempts  INTEGER NOT NULL DEFAULT 0,
        next_at   INTEGER NOT NULL,
        sent_at   INTEGER,
        error     TEXT,
        PRIMARY KEY (event_id, target_id)
    ) WITHOUT ROWID;
    CREATE INDEX idx_notify_due ON notify_deliveries(state, next_at);
    "#,
    // 19: what a destination needs beyond an address, a token and the one field beside them. Only mail
    // has any (the sender, and a user name that is often not the sender), and it is not a secret: the
    // password stays in `secret`.
    r#"
    ALTER TABLE notify_targets ADD COLUMN options TEXT NOT NULL DEFAULT '{}';
    "#,
    // 20: which tracker a play came from is a filter on the Activity page, and the page asks on
    //      every load which trackers the history holds at all. Three seeks rather than three scans.
    r#"
    CREATE INDEX idx_pb_source ON playbacks(source);
    "#,
    // 21: a seek's origin as a number. The label ("27:12 → 33:10") stays for the timeline; the number
    //      is what says whether a seek went backwards, which the rewind heatmap asks of every seek. The
    //      left side of the label is the position playback was expected at, in m:ss or h:mm:ss.
    //      `backup::restore` runs the same backfill for a file from before the column existed.
    r#"
    ALTER TABLE playback_events ADD COLUMN from_s INTEGER;
    UPDATE playback_events SET from_s = (
      WITH c(t) AS (SELECT substr(detail, 1, instr(detail, ' → ') - 1))
      SELECT CASE WHEN length(t) - length(replace(t, ':', '')) = 2
                  THEN CAST(substr(t, 1, instr(t, ':') - 1) AS INTEGER) * 3600
                     + CAST(substr(t, instr(t, ':') + 1, 2) AS INTEGER) * 60 + CAST(substr(t, -2) AS INTEGER)
                  ELSE CAST(substr(t, 1, instr(t, ':') - 1) AS INTEGER) * 60 + CAST(substr(t, -2) AS INTEGER) END
      FROM c)
    WHERE kind = 'seek' AND detail LIKE '%:__ → %';
    CREATE INDEX idx_pbe_kind ON playback_events(kind, playback_id, position_s);
    "#,
    // 22: API keys, and FinStats' own audit log, in one migration: a long-lived credential without a
    //      record of what it did would be a step backwards. A key is stored as the hash of its token,
    //      like a session, and is never part of a backup; the audit log is, being FinStats' own data.
    //      Ids are never reused (AUTOINCREMENT) so an audit row keeps pointing at the right key.
    r#"
    CREATE TABLE api_keys (
        id           INTEGER PRIMARY KEY AUTOINCREMENT,
        token_hash   TEXT NOT NULL UNIQUE,
        user_id      TEXT NOT NULL,
        name         TEXT NOT NULL,
        scope        TEXT NOT NULL,              -- full | calendar
        created_at   INTEGER NOT NULL,
        expires_at   INTEGER,                    -- NULL = until revoked
        last_used_at INTEGER,
        last_used_ip TEXT,
        revoked_at   INTEGER
    );
    CREATE INDEX idx_api_keys_user ON api_keys(user_id);
    CREATE TABLE audit (
        id        INTEGER PRIMARY KEY AUTOINCREMENT,
        at        INTEGER NOT NULL,
        kind      TEXT NOT NULL,
        user_id   TEXT,                          -- who did it; NULL for a failed sign-in of an unknown name, or the scheduler
        user_name TEXT,                          -- as typed, for a failed sign-in
        ip        TEXT,
        key_id    INTEGER,                       -- through which key, when a key did it
        target    TEXT,                          -- what it was about: a user id, a backup name, a key id, a play id
        detail    TEXT NOT NULL DEFAULT '{}',    -- JSON; never a secret
        outcome   TEXT NOT NULL DEFAULT 'ok'     -- ok | failed | refused
    );
    CREATE INDEX idx_audit_at ON audit(at);
    CREATE INDEX idx_audit_user ON audit(user_id, at);
    "#,
    // 24: Public profiles (2.0): what a person chose to publish, and the link that reaches it. The token
    //      is stored as it is, not hashed: it is a link its owner is shown again, and it opens nothing but
    //      what the owner published. Not part of a backup, so a restore never brings an old link back.
    r#"
    CREATE TABLE public_profiles (
        user_id      TEXT PRIMARY KEY,
        token        TEXT NOT NULL UNIQUE,
        published    INTEGER NOT NULL DEFAULT 0,
        display_name TEXT NOT NULL DEFAULT '',
        show_avatar  INTEGER NOT NULL DEFAULT 0,
        sections     TEXT NOT NULL DEFAULT '{}',   -- {"totals","habits","recap","recent"}: bools, all off
        created_at   INTEGER NOT NULL,
        updated_at   INTEGER NOT NULL
    ) WITHOUT ROWID;
    "#,
    // 25: An import asks, for every row, whether this person already has this play of this title. The
    //      title index alone made that read every play of the title by anybody, which is quadratic in a big import.
    "CREATE INDEX idx_pb_user_item ON playbacks(user_id, item_id, started_at);",
    // 26: …and the same by where a play ended, for the other half of the rule: two trackers agree about the end.
    "CREATE INDEX idx_pb_user_item_end ON playbacks(user_id, item_id, ended_at);",
    // 27: Re-linking sweeps only the titles it moved plays onto. Before, it swept the whole history at every
    //      start and library read; an install coming from before that sweep existed (2.0.0) is swept once, here.
    crate::relinked_duplicates_sql!("COALESCE((SELECT json_extract(value, '$.merge_window_s') FROM settings WHERE key = 'settings'), 600)"),
    // user_version 27 (the labels above run one ahead of it): The order one person's sessions were made in.
    //      `created_at` is whole seconds and the table has no rowid, so among sign-ins of one second the one
    //      that gave way to the limit was picked by its token's hash, not its age.
    "ALTER TABLE sessions ADD COLUMN seq INTEGER NOT NULL DEFAULT 0;",
    // user_version 28: How each of FinStats' own jobs last ended (2.0.4). An interval trigger counts from the
    //      last run, and a start must not forget it: every job used to run again at every start. Re-readable,
    //      so not part of a backup.
    r#"
    CREATE TABLE task_runs (
        task        TEXT PRIMARY KEY,
        state       TEXT NOT NULL,            -- ok | error
        started_at  INTEGER,
        finished_at INTEGER,
        message     TEXT,
        error       TEXT
    ) WITHOUT ROWID;
    "#,
    // user_version 29: A person's portrait has an image tag of its own (2.0.4): the cache names a picture after it, and
    //      a portrait replaced in Jellyfin re-saves the person, not the titles they are in.
    "ALTER TABLE item_people ADD COLUMN image_tag TEXT;",
    // user_version 30: Watchlists (2.1.0): the films and shows somebody means to watch. An entry names its title by
    //      the item in the library or, when it is not there yet, by its provider ids, and keeps enough of it (kind,
    //      title, year, ids) to be read without the library. Somebody's own and not Jellyfin's to give back, so it is
    //      part of a backup. AUTOINCREMENT: an id a page still holds never comes to mean another entry.
    r#"
    CREATE TABLE watchlist (
        id       INTEGER PRIMARY KEY AUTOINCREMENT,
        user_id  TEXT NOT NULL,
        kind     TEXT NOT NULL,             -- Movie | Series
        item_id  TEXT,                      -- the title in the library, once it has been; kept after it is removed
        tmdb_id  TEXT,
        tvdb_id  TEXT,
        imdb_id  TEXT,
        title    TEXT NOT NULL,
        year     INTEGER,
        added_at INTEGER NOT NULL
    );
    CREATE INDEX idx_watchlist_user ON watchlist(user_id, added_at);
    CREATE UNIQUE INDEX idx_watchlist_item ON watchlist(user_id, item_id) WHERE item_id IS NOT NULL;
    "#,
    // user_version 31: Whether an entry's title was missing from the library at the last look, and when it came (2.1.1).
    //      An arrival is a title that was not here and now is: a new item alone also means a replaced file (a new path
    //      is a new id), which announced "now on the server" for titles that never left.
    r#"
    ALTER TABLE watchlist ADD COLUMN missing INTEGER NOT NULL DEFAULT 1;
    ALTER TABLE watchlist ADD COLUMN arrived_at INTEGER;
    UPDATE watchlist SET missing = NOT EXISTS (SELECT 1 FROM items i WHERE i.id = watchlist.item_id AND i.removed = 0);
    "#,
    // user_version 32: A title's original-language name, beside the one Jellyfin shows (2.1.2): Plex, Tautulli or an old
    //      library may know Squid Game only as 오징어 게임, and a title is found by either. Filled by the next library read.
    "ALTER TABLE items ADD COLUMN original_title TEXT;",
    // user_version 33: Where the owner located a title the library did not have under its name (2.1.2): plays move
    //      to it, and anything that comes under the same id again (a re-import) is attached by the choice.
    r#"
    CREATE TABLE located (
        from_id TEXT PRIMARY KEY,           -- the id plays pointed at that the library does not have
        to_id   TEXT NOT NULL,              -- the title the owner said it is
        at      INTEGER NOT NULL,
        by      TEXT                        -- who said so
    );
    "#,
    // user_version 34: Where a file that holds several episodes ends (2.2.0): "S01E01-E02" is numbered 1 and ends at 2,
    //      and without the end every such file reads as a missing episode beside it. Only a library read brings it, so
    //      the last one is forgotten: the setting and the kept run both, since 2.0.4 the scheduler goes by the run.
    r#"
    ALTER TABLE items ADD COLUMN index_number_end INTEGER;
    DELETE FROM settings WHERE key = 'library_synced_at';
    DELETE FROM task_runs WHERE task = 'sync_libraries';
    "#,
    // user_version 35: Library health (2.2.0): what is wrong with a file beside its neighbours. The findings are worked
    //      out again after every library read and are not part of a backup; a dismissal is the owner's and is. One finding
    //      may span libraries (a film in an HD and a 4K one), hence a table of its own for the library filter.
    r#"
    CREATE TABLE health_findings (
        key          TEXT PRIMARY KEY,      -- kind:subject ids, the same at every recompute
        kind         TEXT NOT NULL,
        item_id      TEXT NOT NULL,         -- where a click leads
        title        TEXT NOT NULL,
        evidence     TEXT NOT NULL,         -- JSON: the numbers, and nothing about plays or people
        fingerprint  TEXT NOT NULL,         -- what the rule read, hashed
        wasted_bytes INTEGER,
        found_at     INTEGER NOT NULL
    ) WITHOUT ROWID;
    CREATE INDEX idx_health_kind ON health_findings(kind, title);
    CREATE TABLE health_libraries (
        key        TEXT NOT NULL,
        library_id TEXT NOT NULL,
        PRIMARY KEY (key, library_id)
    ) WITHOUT ROWID;
    CREATE INDEX idx_health_libraries_library ON health_libraries(library_id, key);
    CREATE TABLE health_dismissed (
        key         TEXT PRIMARY KEY,
        fingerprint TEXT NOT NULL,          -- the finding as it was dismissed; a changed file is looked at again
        note        TEXT,
        at          INTEGER NOT NULL,
        by          TEXT
    );
    "#,
    // user_version 36: Appearance (2.2.0): the FinUI preset one person chose, how FinStats looks to them and nobody
    //      else. No row: FinUI as it ships. Theirs to keep, so it travels in a backup.
    r#"
    CREATE TABLE appearance (
        user_id      TEXT PRIMARY KEY,
        finui_preset TEXT NOT NULL,
        updated_at   INTEGER NOT NULL
    ) WITHOUT ROWID;
    "#,
    // user_version 37: The trash (2.2.0): a deleted play keeps its row for 30 days so it can come back, and is out of
    //      every reading of history meanwhile. `visible_playbacks` is that history, and what every read of it goes
    //      through; `trashed_playbacks` is the trash; the table itself is read only for identity (a test holds the
    //      list). The index is the trash alone, so listing it and purging it cost nothing when it is empty.
    r#"
    ALTER TABLE playbacks ADD COLUMN deleted_at INTEGER;
    CREATE INDEX idx_playbacks_trash ON playbacks(deleted_at) WHERE deleted_at IS NOT NULL;
    CREATE VIEW visible_playbacks AS SELECT * FROM playbacks WHERE deleted_at IS NULL;
    CREATE VIEW trashed_playbacks AS SELECT * FROM playbacks WHERE deleted_at IS NOT NULL;
    "#,
    // user_version 38: Capacity (2.3.0): what the busiest moments, the disks and the server's settings say, worked out
    //      after a library read and a read of the server's details, never on a request. The facts live in the settings
    //      key `capacity`; the findings here, dismissed through `health_dismissed` like Library health's.
    r#"
    CREATE TABLE capacity_findings (
        key         TEXT PRIMARY KEY,
        kind        TEXT NOT NULL,
        title       TEXT NOT NULL,
        evidence    TEXT NOT NULL,
        fingerprint TEXT NOT NULL,
        found_at    INTEGER NOT NULL
    ) WITHOUT ROWID;
    "#,
    // user_version 39: Recently added by kind (2.3.0): one kind walks its own type newest first and stops at the shelf's
    //      end. Through every title's newest first, a kind the library has few of was a walk of the whole library.
    r#"
    CREATE INDEX idx_items_type_added ON items(type, date_created DESC) WHERE removed = 0 AND date_created IS NOT NULL;
    "#,
    // user_version 40: The welcome (2.3.0): who has been through it, once a person whatever browser they sign in on.
    //      Theirs to keep, so it travels in a backup.
    r#"
    CREATE TABLE welcomed (
        user_id TEXT PRIMARY KEY,
        at      INTEGER NOT NULL
    ) WITHOUT ROWID;
    "#,
    // user_version 41: What of the library each person may see, as Jellyfin decides it (2.3.1). From each user's policy:
    //      every library or the ones named (`access_all`, NULL until a read has said, which opens nothing), and what hides
    //      items inside them (`access_hides`: the rating cap, tags and unrated kinds, NULL when nothing does). For a person
    //      something hides items from, `visible_items` is what Jellyfin itself listed for them, and it counts only while
    //      `visible_for` is the policy it was read under. None of it is in a backup: Jellyfin gives it back.
    r#"
    ALTER TABLE users ADD COLUMN access_all INTEGER;
    ALTER TABLE users ADD COLUMN access_libraries TEXT;
    ALTER TABLE users ADD COLUMN access_hides TEXT;
    ALTER TABLE users ADD COLUMN visible_for TEXT;
    CREATE TABLE visible_items (
        user_id TEXT NOT NULL,
        item_id TEXT NOT NULL,
        PRIMARY KEY (user_id, item_id)
    ) WITHOUT ROWID;
    "#,
    // user_version 42: Whether Jellyfin lets each person in from outside the home network (2.3.1), from the same policy
    //      as their access, so it is applied to every request and not only at sign-in. 1 until a read or a sign-in says.
    r#"
    ALTER TABLE users ADD COLUMN remote_access INTEGER NOT NULL DEFAULT 1;
    "#,
    // user_version 43: A restore looks for a double of each audit row by all it compares (`backup::AUDIT_DOUBLE`), not
    //      by its moment alone: a file of rows sharing one moment, restored a second time, read every one of them for each.
    r#"
    CREATE INDEX idx_audit_double ON audit(at, kind, COALESCE(user_id, ''), COALESCE(target, ''), detail);
    "#,
    // user_version 44: The language a title was made in (2.4.0), which Jellyfin says since 12.0, as `media::language_code`
    //      writes it. Only a library read brings it, so the last one is forgotten, as in 34.
    r#"
    ALTER TABLE items ADD COLUMN original_language TEXT;
    DELETE FROM settings WHERE key = 'library_synced_at';
    DELETE FROM task_runs WHERE task = 'sync_libraries';
    "#,
    // user_version 45: What each API key may open (2.5.0, `grants.rs`): its permissions by name, whose data, from which
    //      addresses and from when, where a key was `full` or `calendar`. One from before keeps what it could do: every
    //      permission there was when this was written, by name, so one added later is nobody's until it is given.
    r#"
    ALTER TABLE api_keys ADD COLUMN permissions TEXT NOT NULL DEFAULT '[]';   -- JSON: ["activity:read", …]
    ALTER TABLE api_keys ADD COLUMN everyone    INTEGER NOT NULL DEFAULT 0;   -- 0 = its maker's own data alone
    ALTER TABLE api_keys ADD COLUMN ip_allow    TEXT NOT NULL DEFAULT '[]';   -- JSON: addresses and ranges, [] = from anywhere
    ALTER TABLE api_keys ADD COLUMN ip_deny     TEXT NOT NULL DEFAULT '[]';
    ALTER TABLE api_keys ADD COLUMN starts_at   INTEGER;                      -- NULL = from when it was made
    ALTER TABLE api_keys ADD COLUMN updated_at  INTEGER;
    ALTER TABLE api_keys ADD COLUMN rolled_at   INTEGER;                      -- its secret was last replaced
    UPDATE api_keys SET everyone = 1, permissions = '["now_playing:read","activity:edit","statistics:read","recap:read","library:edit","health:edit","upcoming:read","calendar:read","requests:read","downloads:read","watchlist:edit","profile:edit","notifications:edit","keys:read","server:read","addresses:read","security:edit","tasks:edit","settings:edit","imports:edit","connections:read","backups:edit","audit:read","access:read"]'
      WHERE scope = 'full';
    UPDATE api_keys SET permissions = '["calendar:read"]' WHERE scope = 'calendar';
    ALTER TABLE api_keys DROP COLUMN scope;
    "#,
    // user_version 46: Templates of one's own for API keys (2.5.0): a name, the permissions and whose data, to start a
    //      key from. It opens nothing and holds no secret; theirs to keep, so it travels in a backup, where its id means
    //      nothing and (user_id, name) says which it is.
    r#"
    CREATE TABLE key_templates (
        id          INTEGER PRIMARY KEY,
        user_id     TEXT NOT NULL,
        name        TEXT NOT NULL,
        permissions TEXT NOT NULL DEFAULT '[]',   -- JSON: ["activity:read", …]
        everyone    INTEGER NOT NULL DEFAULT 0,   -- 0 = for a key that reads its maker's own data
        created_at  INTEGER NOT NULL,
        UNIQUE (user_id, name)
    );
    "#,
    // user_version 47: Servers (2.5.0). Jellyfin makes an item's id from its type and path, so two servers that mount
    //      the same folders give one id to two titles, and nothing said where a play had happened. Every Jellyfin
    //      FinStats follows gets a row here, and its number stands in front of every id of that server (`ids.rs`):
    //      `c41d77aa…` of the first server is kept as `1:c41d77aa…`. This makes the first server from what the settings
    //      called it; `servers::file_under` then gives every id written before its server, in this same transaction
    //      (`AFTER`). A play says where it was from its own ids, so nothing can make it say otherwise; an activity log
    //      line names no id of its own, so it carries the number.
    r#"
    CREATE TABLE servers (
        id          INTEGER PRIMARY KEY AUTOINCREMENT,   -- FinStats' own number for it, never given twice
        jellyfin_id TEXT,                                 -- what the server calls itself; NULL until it has answered
        name        TEXT NOT NULL,                        -- as Jellyfin names it
        custom_name TEXT,                                 -- the owner's own name for it; NULL = Jellyfin's
        version     TEXT,
        sign_in     INTEGER NOT NULL DEFAULT 1,           -- its accounts may sign in to FinStats
        play_links  INTEGER NOT NULL DEFAULT 1,           -- offered where a title is opened in Jellyfin
        added_at    INTEGER NOT NULL
    );
    INSERT INTO servers(id, name, version, added_at)
      VALUES (1, COALESCE((SELECT value FROM settings WHERE key = 'server_name'), 'Jellyfin'), (SELECT value FROM settings WHERE key = 'server_version'), CAST(strftime('%s', 'now') AS INTEGER));
    DELETE FROM settings WHERE key IN ('server_name', 'server_version');
    ALTER TABLE playbacks ADD COLUMN server_id INTEGER GENERATED ALWAYS AS (CAST(substr(user_id, 1, instr(user_id, ':') - 1) AS INTEGER)) VIRTUAL;
    ALTER TABLE server_events ADD COLUMN server_id INTEGER NOT NULL DEFAULT 1;
    "#,
    // user_version 48: Theme media (2.5.1). A client plays a title's theme song (or theme video) by itself when somebody
    //      opens its page, and Jellyfin lists it as a session like any play. It is kept, with what Jellyfin calls it
    //      (`ExtraType`), and out of history: both views leave Jellyfin's two kinds of theme media out by name
    //      (`playback::THEME_MEDIA`). The plays from before the mark are marked by what they have in common
    //      (`unmarked_theme_song_sql!`), the condition a restore of an older backup asks of its plays too.
    concat!(
        "
    ALTER TABLE playbacks ADD COLUMN extra_type TEXT;
    UPDATE playbacks SET extra_type = 'ThemeSong' WHERE ", crate::unmarked_theme_song_sql!(), ";
    DROP VIEW visible_playbacks;
    CREATE VIEW visible_playbacks AS SELECT * FROM playbacks WHERE deleted_at IS NULL AND extra_type IS NOT 'ThemeSong' AND extra_type IS NOT 'ThemeVideo';
    DROP VIEW trashed_playbacks;
    CREATE VIEW trashed_playbacks AS SELECT * FROM playbacks WHERE deleted_at IS NOT NULL AND extra_type IS NOT 'ThemeSong' AND extra_type IS NOT 'ThemeVideo';
    "
    ),
];

/// What a migration needs done that SQL alone cannot say, by the schema version it brings: run right after its SQL, in
/// the same transaction, so the two happen together or not at all.
type After = fn(&Connection, crate::servers::Report) -> Result<()>;
const AFTER: &[(usize, After)] = &[(47, |tx, report| crate::servers::file_under(tx, crate::ids::FIRST, report))];

/// Apply migration `index` (the one that brings schema version `index + 1`) to a transaction or a connection: its SQL,
/// then what it needs done besides. Does not record the version.
pub(crate) fn apply(conn: &Connection, index: usize, report: crate::servers::Report) -> Result<()> {
    conn.execute_batch(MIGRATIONS[index])?;
    if let Some((_, after)) = AFTER.iter().find(|(version, _)| *version == index + 1) {
        after(conn, report)?;
    }
    Ok(())
}

/// One look at the file before anything opens it for real. The pool retries a connection that fails for its whole
/// 30-second timeout and then says only "timed out waiting for connection", and its first connection switches the
/// file to WAL (a write) before any check could run. So a file that is damaged, is not a database, or is another
/// program's database is refused here, at once, by name, having only been read.
fn preflight(path: &Path) -> Result<()> {
    let shown = path.display();
    let recover = "Nothing was changed. If this is FinStats' database and it was damaged, stop FinStats and put the newest \
                   copy from pre-update-backups/ (or restore one from backups/) in its place.";
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => bail!("{shown} cannot be read ({e}). Nothing was changed."),
        Ok(m) if m.is_dir() => bail!("{shown} is a folder, not a database. Nothing was changed."),
        Ok(m) if m.len() == 0 => return Ok(()), // an empty file is a new database, as SQLite itself treats it
        Ok(_) => {}
    }
    // SQLite opens a file it may not write read-only without a word, and the first write fails much later.
    if let Err(e) = std::fs::OpenOptions::new().read(true).write(true).open(path) {
        bail!("{shown} cannot be written ({e}). Nothing was changed. It must belong to the user FinStats runs as, with write permission.");
    }
    let read = (|| -> rusqlite::Result<(i64, Vec<String>)> {
        let c = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let mut stmt = c.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?;
        let tables = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((version, tables))
    })();
    match read {
        Err(e) => bail!("{shown} is damaged or is not a database ({e}). {recover}"),
        Ok((0, tables)) if !tables.is_empty() => bail!(
            "{shown} is another program's database (it holds {}, which FinStats did not make), so FinStats will not write into it. \
             Nothing was changed. Point FINSTATS_DATA_DIR at a folder of FinStats' own.",
            tables.iter().take(5).map(|t| format!("`{t}`")).collect::<Vec<_>>().join(", ")
        ),
        Ok(_) => Ok(()),
    }
}

impl Db {
    #[cfg(test)]
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_reporting(path, &crate::servers::silent)
    }

    /// `open`, saying where an update is as it goes (`servers::Step`): the copy taken first, then what the migrations
    /// rewrite. For the screen shown while a large database is brought up to date (`update.rs`).
    pub fn open_reporting(path: &Path, report: crate::servers::Report) -> Result<Self> {
        Self::open_all(path, crate::upgrade::STEPS, report)
    }

    /// `open`, with the upgrade steps to apply named (a test names its own).
    #[cfg(test)]
    pub(crate) fn open_with(path: &Path, steps: &[crate::upgrade::Step]) -> Result<Self> {
        Self::open_all(path, steps, &crate::servers::silent)
    }

    fn open_all(path: &Path, steps: &[crate::upgrade::Step], report: crate::servers::Report) -> Result<Self> {
        preflight(path)?;
        let manager = SqliteConnectionManager::file(path).with_init(|c| {
            c.execute_batch(&format!(
                "PRAGMA journal_mode = WAL;
                 PRAGMA synchronous = NORMAL;
                 PRAGMA foreign_keys = ON;
                 PRAGMA busy_timeout = 15000;
                 PRAGMA temp_store = MEMORY;
                 PRAGMA cache_size = -{PAGE_CACHE_KB};
                 PRAGMA journal_size_limit = {JOURNAL_LIMIT};"
            ))?;
            // Every transaction takes the write lock as it begins, waiting its turn under busy_timeout, so one that reads
            // before it writes can never be refused its write by a commit in between (SQLITE_BUSY_SNAPSHOT). The one
            // transaction that only reads (a backup's consistent snapshot) asks for a deferred one by name.
            c.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
            Ok(())
        });
        let pool = r2d2::Pool::builder()
            .max_size(6)
            .min_idle(Some(1))
            .build(manager)
            .context("opening database")?;
        let db = Db { pool };
        let running = env!("CARGO_PKG_VERSION");
        refuse_downgrade(&*db.conn()?, running)?;
        back_up_before_update(&*db.conn()?, path, running, report)?;
        // No schema yet: a database made just now, which needs none of the steps that bring an older one up to date.
        let fresh = db.conn()?.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 0;
        db.migrate(report)?;
        crate::upgrade::run(&mut *db.conn()?, steps, fresh, running)?;
        record_version(&*db.conn()?, running)?;
        Ok(db)
    }

    /// A migrated database that exists only for the length of a test.
    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        let manager = SqliteConnectionManager::memory().with_init(|c| c.execute_batch("PRAGMA foreign_keys = ON;"));
        // One connection: every caller must see the same in-memory database.
        let db = Db { pool: r2d2::Pool::builder().max_size(1).build(manager)? };
        db.migrate(&crate::servers::silent)?;
        Ok(db)
    }

    fn migrate(&self, report: crate::servers::Report) -> Result<()> {
        let mut conn = self.pool.get()?;
        let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        // A migration may rewrite every row there is (47 does): with the pages' own small cache, a million plays took
        // 41 s, and 25 s with this one. Given back below, since the connection goes on to serve pages.
        let roomy = (current as usize) < MIGRATIONS.len();
        if roomy {
            conn.execute_batch(&format!("PRAGMA cache_size = -{MIGRATING_CACHE_KB}"))?;
        }
        if current < SERVERS_AT && current > 0 {
            let available = mem_available();
            let path = conn.path().filter(|p| !p.is_empty()).map(std::path::PathBuf::from);
            if let Some(path) = &path {
                read_through(path, available, report);
            }
            // The indexes of history are built again, each by a sort of every play. In memory that is the fewest
            // bytes written; a sort too large for the memory there is to spare is written out as it goes, beside the
            // database, where the room was asked for (never under /tmp, which in a container is another, smaller disk).
            let plays: i64 = conn.query_row("SELECT COUNT(*) FROM playbacks", [], |r| r.get(0)).unwrap_or(0);
            if !sort_fits_in_memory(plays.max(0) as u64, available) {
                let beside = path.as_deref().and_then(Path::parent).and_then(Path::to_str).map(|dir| dir.replace('\'', "''"));
                conn.execute_batch("PRAGMA temp_store = FILE")?;
                // A folder SQLite will not write a sort in is not a reason to stop: it then uses the system's own.
                if let Some(dir) = beside {
                    let _ = conn.execute_batch(&format!("PRAGMA temp_store_directory = '{dir}'"));
                }
            }
        }
        for i in (current as usize)..MIGRATIONS.len() {
            let tx = conn.transaction()?;
            apply(&tx, i, report)?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)?;
            tx.commit()?;
            tracing::info!("applied database migration {}", i + 1);
        }
        if roomy {
            conn.execute_batch(&format!("PRAGMA cache_size = -{PAGE_CACHE_KB}; PRAGMA temp_store = MEMORY;"))?;
            let _ = conn.execute_batch("PRAGMA temp_store_directory = ''");
        }
        Ok(())
    }

    /// Run blocking database work off the async runtime.
    pub async fn call<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        let pool = self.pool.clone();
        // The request's language goes along: whatever the closure says in words is said in it.
        let lang = crate::i18n::current();
        tokio::task::spawn_blocking(move || {
            let mut conn = pool.get().context("database pool exhausted")?;
            crate::i18n::within(lang, || f(&mut conn))
        })
        .await
        .context("database task panicked")?
    }

    /// Synchronous access for code that is already on a blocking thread.
    pub fn conn(&self) -> Result<r2d2::PooledConnection<SqliteConnectionManager>> {
        self.pool.get().context("database pool exhausted")
    }
}

/// A folder only the user FinStats runs as may enter (0700), made with what leads to it if need be. One already there
/// is narrowed to that: everything FinStats keeps holds the Jellyfin key, somebody's secrets or everybody's history.
pub fn private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    let perms = std::fs::metadata(path)?.permissions();
    if perms.mode() & 0o077 != 0 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(perms.mode() & !0o077))?;
    }
    Ok(())
}

/// Narrow a file FinStats keeps to its own user (0600), if anybody else may read or write it. Best effort: a file it
/// does not own is left as it is.
pub fn private_file(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(m) = std::fs::metadata(path)
        && m.permissions().mode() & 0o077 != 0
    {
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(m.permissions().mode() & 0o700));
    }
}

/// How FinStats creates a file of its own: new (never over another), readable and writable by its user alone.
pub fn private_new_file() -> std::fs::OpenOptions {
    use std::os::unix::fs::OpenOptionsExt;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true).mode(0o600);
    o
}

/// Settings key: the newest FinStats version that has opened this database.
/// The page cache of a connection that serves pages, and of the one that migrates while it does, in KB.
const PAGE_CACHE_KB: i64 = 8000;
const MIGRATING_CACHE_KB: i64 = 64_000;

/// The schema version that files everything under its server (migration 47): a database below it has its whole history
/// rewritten when it is opened.
const SERVERS_AT: i64 = 47;

/// What opening this database is about to rewrite, read without changing anything: the version that last opened it and
/// how large it is. `None` when no history will be rewritten: a new database, one already there, or one that cannot be
/// read (`open` says why).
pub struct Pending {
    pub from: Option<String>,
    pub bytes: u64,
}

pub fn pending_rewrite(path: &Path) -> Option<Pending> {
    let bytes = std::fs::metadata(path).ok().filter(|m| m.is_file() && m.len() > 0)?.len();
    let c = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    let schema: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).ok()?;
    if !(1..SERVERS_AT).contains(&schema) {
        return None;
    }
    let from = c.query_row("SELECT value FROM settings WHERE key = ?1", [VERSION_KEY], |r| r.get::<_, String>(0)).ok();
    Some(Pending { from, bytes })
}

/// What a rewrite of the whole history keeps beside the database until it is done, in tenths of the database's size.
/// Measured on four million plays (5.07 GB): the journal grew to 3.99 GB before the update ended, eight tenths, and
/// the sort of an index is written beside it for a moment. Asked for as the whole size.
pub const REWRITE_KEEPS_TENTHS: u64 = 10;
/// The least room asked for on top of that.
pub const HEADROOM_MIN: u64 = 256 << 20;

/// The free room an update that rewrites the history is asked to have, for a database of this size: what it keeps
/// until it is done, and room to spare (a tenth of that, `HEADROOM_MIN` at the least), since a disk that fills while
/// FinStats runs stops more than the update.
pub fn room_for_a_rewrite(db_bytes: u64) -> u64 {
    let keeps = db_bytes.saturating_mul(REWRITE_KEEPS_TENTHS) / 10;
    keeps.saturating_add((keeps / 10).max(HEADROOM_MIN))
}

/// The update was not begun: the data folder has less room than it needs.
#[derive(Debug)]
pub struct NoRoom {
    pub needs: u64,
    pub free: u64,
}

impl std::fmt::Display for NoRoom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let gb = |n: u64| format!("{:.1} GB", n as f64 / (1u64 << 30) as f64);
        write!(f, "this update needs about {} free in the data folder while it runs, and {} is free. Nothing was changed. Free some room and start again.", gb(self.needs), gb(self.free))
    }
}

impl std::error::Error for NoRoom {}

/// Whether a folder with `free` bytes has the room a rewrite of a database of `db_bytes` needs. A folder whose room
/// cannot be read is let through: the update is all or nothing, so a disk that does fill costs time and nothing else.
pub fn enough_room(db_bytes: u64, free: Option<u64>) -> std::result::Result<(), NoRoom> {
    let needs = room_for_a_rewrite(db_bytes);
    match free {
        Some(free) if free < needs => Err(NoRoom { needs, free }),
        _ => Ok(()),
    }
}

/// The room an update asked for and what there was, when that is why it stopped.
pub fn room_of(e: &anyhow::Error) -> Option<(u64, u64)> {
    e.chain().find_map(|cause| cause.downcast_ref::<NoRoom>()).map(|r| (r.needs, r.free))
}

/// The free room of the disk a folder is on, for the user FinStats runs as. `None` where it cannot be read.
pub fn free_bytes(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut said = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is a NUL-terminated string that outlives the call, and `said` is room for one `statvfs`, which the
    // call fills when it answers 0 and which is read only then.
    let said = unsafe {
        if libc::statvfs(path.as_ptr(), said.as_mut_ptr()) != 0 {
            return None;
        }
        said.assume_init()
    };
    Some((said.f_bavail as u64).saturating_mul(said.f_frsize as u64))
}

/// Read the database's file through once, from its first byte to its last, so that it is in the system's memory before
/// a rewrite of the whole history reads it table by table and index by index. Those reads follow each tree's own
/// order, which is no order on the disk: dropping six indexes of four million plays took 73 s on a fast disk with
/// nothing in memory, and on a hard disk every one of those reads is a turn of the platter. In order, the same file
/// is read as fast as the disk can hand it over. Not done when the file would not fit in the memory there is to spare
/// (`available`, `None` where that cannot be told): it would be read and dropped again. Never an error: it only saves time.
fn read_through(path: &Path, available: Option<u64>, report: crate::servers::Report) {
    use std::io::Read;
    let Ok(meta) = std::fs::metadata(path) else { return };
    let whole = meta.len();
    if !available.is_some_and(|free| whole <= free / 2) {
        return;
    }
    let Ok(mut file) = std::fs::File::open(path) else { return };
    let mut buf = vec![0u8; 4 << 20];
    let (mut read, mut said) = (0u64, std::time::Instant::now());
    report(crate::servers::Step::Server, 0, whole);
    while let Ok(n) = file.read(&mut buf) {
        if n == 0 {
            break;
        }
        read += n as u64;
        if said.elapsed() >= std::time::Duration::from_millis(200) {
            said = std::time::Instant::now();
            report(crate::servers::Step::Server, read.min(whole), whole);
        }
    }
}

/// What the sort of one index of history holds in memory, a play: four million plays took 572 MB at the most, of which
/// 64 MB was the page cache (measured 2026-12-16).
const SORT_BYTES_A_PLAY: u64 = 128;

/// Whether an index of this many plays can be sorted in memory: when the sort is no more than a quarter of the memory
/// the system has to spare. Where that cannot be told, it cannot.
fn sort_fits_in_memory(plays: u64, available: Option<u64>) -> bool {
    available.is_some_and(|free| plays.saturating_mul(SORT_BYTES_A_PLAY) <= free / 4)
}

/// The memory the system could give a program just now (`MemAvailable`), in bytes.
fn mem_available() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    mem_available_in(&info)
}

fn mem_available_in(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find(|l| l.starts_with("MemAvailable:"))?;
    line.split_whitespace().nth(1)?.parse::<u64>().ok()?.checked_mul(1024)
}

/// The size of the database as it stands on the disk: its file and what is written beside it and not yet in it.
fn size_on_disk(path: &Path) -> u64 {
    let len = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let wal = path.with_file_name(format!("{}-wal", path.file_name().and_then(|n| n.to_str()).unwrap_or("finstats.db")));
    len(path).saturating_add(len(&wal))
}

/// Whether an update stopped because the disk ran out of room: it was refused for it before it began (`NoRoom`), or
/// SQLite or the system said so half way (no space left, or a file larger than it may be).
pub fn out_of_room(e: &anyhow::Error) -> bool {
    e.chain().any(|cause| {
        if cause.downcast_ref::<NoRoom>().is_some() {
            return true;
        }
        if let Some(rusqlite::Error::SqliteFailure(code, _)) = cause.downcast_ref::<rusqlite::Error>() {
            return code.code == rusqlite::ErrorCode::DiskFull;
        }
        cause.downcast_ref::<std::io::Error>().is_some_and(|io| matches!(io.raw_os_error(), Some(27 | 28)))
    })
}

const VERSION_KEY: &str = "app_version";
/// Settings key: the copy an update took before it changed anything, while that update is not done.
const UPDATE_COPY_KEY: &str = "update_copy";

/// `1.2.3` as a comparable triple; a pre-release or build suffix (`-rc.1`, `+abc`) is ignored.
pub(crate) fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.trim().split(['-', '+']).next()?.split('.').map(|p| p.parse::<u64>().ok());
    let triple = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(triple)
}

/// A database only moves forward. An older FinStats knows nothing about the tables and columns a newer one added,
/// would skip the migrations without a word and write rows the newer one then misreads, so it refuses to start
/// instead. Checked before anything is written; a stored version nobody can read counts as newer.
fn refuse_downgrade(conn: &Connection, running: &str) -> Result<()> {
    let schema: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if schema == 0 {
        return Ok(()); // brand new: there is no settings table yet
    }
    // No entry: last opened by a release from before versions were recorded (1.0.4 or older).
    let stored = get_setting(conn, VERSION_KEY)?;
    // Unreadable is refused like newer, since it may be, but said as what it is: only a hand edit makes it.
    if let Some(s) = stored.as_deref().filter(|s| parse_version(s).is_none()) {
        bail!(
            "this database records the last FinStats to open it as [{s}], which is not a version FinStats can read,\n\
             so this FinStats {running} cannot tell whether the database is newer than it. Nothing was changed.\n\
             It is the app_version setting. Write the version that last ran here as three numbers, without quotes,\n\
             and never an older one than that:   sqlite3 finstats.db \"UPDATE settings SET value='x.y.z' WHERE key='app_version'\""
        )
    }
    let newer = stored.as_deref().is_some_and(|s| match (parse_version(s), parse_version(running)) {
        (Some(theirs), Some(ours)) => theirs > ours,
        _ => true,
    });
    if !newer && schema as usize <= MIGRATIONS.len() {
        return Ok(());
    }
    let theirs = stored.map(|s| format!("FinStats {s}")).unwrap_or_else(|| "a newer FinStats".into());
    bail!(
        "this database was last used by {theirs}, and this is the older FinStats {running}.\n\n\
         An older version cannot safely open a newer database, so it will not start. Nothing was changed.\n\
         Fix it by running that version or a newer one again (with Docker: the image tag you used before),\n\
         or start this version on an empty data folder and bring your history back from one of the files in\n\
         the old folder's backups/ directory:   finstats restore <file>\n\
         (that brings back the history; add --with-settings for its settings and permissions too)"
    )
}

/// Whether opening this database is an *update* worth snapshotting first: a populated database (it has
/// a schema, so it holds data) that a different FinStats version is now opening, or that still has
/// migrations to run. A brand-new database has nothing to protect, and the same version restarting is
/// not an update.
fn is_update(schema: i64, stored: Option<&str>, running: &str, migrations_len: usize) -> bool {
    schema > 0 && ((schema as usize) < migrations_len || stored != Some(running))
}

/// Kept apart from the exportable JSON backups in `backups/`: these are byte-for-byte copies of the
/// whole database, the library and the secrets included, for going back locally if an upgrade breaks
/// something, so they are never served over the API.
const PRE_UPDATE_DIR: &str = "pre-update-backups";
const PRE_UPDATE_KEEP: usize = 3;

/// The most the write-ahead journal keeps on disk once it has been checkpointed (64 MB).
const JOURNAL_LIMIT: i64 = 64 * 1024 * 1024;

/// Before a newer FinStats touches an older database, copy the whole thing, so that nothing an upgrade
/// might break (a migration, or the new binary writing rows the old one cannot) can lose the user's
/// data beyond recovery. They can go back to the copy and report the bug without having lost anything.
/// The copy is a consistent full snapshot (`VACUUM INTO`), taken before any migration runs. Missing the
/// copy is only fatal when migrations are pending (the risky case); a plain version bump warns and goes on.
fn back_up_before_update(conn: &Connection, path: &Path, running: &str, report: crate::servers::Report) -> Result<()> {
    let schema: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if schema == 0 {
        return Ok(()); // brand new: no settings table yet, and no data to protect
    }
    let stored = get_setting(conn, VERSION_KEY)?;
    if !is_update(schema, stored.as_deref(), running, MIGRATIONS.len()) {
        return Ok(());
    }
    let from = stored.as_deref().unwrap_or("an unknown earlier version");
    let pending = (schema as usize) < MIGRATIONS.len();
    if std::env::var("FINSTATS_SKIP_PREUPDATE_BACKUP").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")) {
        tracing::warn!("update detected ({from} -> {running}) but FINSTATS_SKIP_PREUPDATE_BACKUP is set; not backing up first");
        return Ok(());
    }
    let dir = path.parent().unwrap_or_else(|| Path::new(".")).join(PRE_UPDATE_DIR);
    let tag = snapshot_tag(stored.as_deref());
    // An update that rewrites the history needs room while it runs: asked for here, before the copy and again after
    // it, since a copy takes its own room on a disk that cannot share blocks between two files and none where it can.
    let rewrites = schema < SERVERS_AT;
    let room = || if rewrites { enough_room(size_on_disk(path), free_bytes(path.parent().unwrap_or_else(|| Path::new(".")))) } else { Ok(()) };
    room()?;
    // The version is recorded only once an update is done, so one that failed after a migration is an update again at
    // the next start, which a supervisor makes at once. A copy of that half-updated database is no use to the version
    // before, and three of them pruned the one that was. The copy this update took is noted in the database itself: a
    // folder cannot tell it from the copy of an earlier update from the same version that finished.
    if let Some(kept) = get_setting(conn, UPDATE_COPY_KEY)?.map(|name| dir.join(name)).filter(|p| p.exists()) {
        tracing::warn!("this update ({from} -> {running}) stopped part way at an earlier start; the copy from before it, {}, is kept as it is", kept.display());
        report(crate::servers::Step::Copy, 1, 1);
        return Ok(());
    }
    let stamp = crate::dates::said(now(), &crate::dates::zone(), "%Y%m%d-%H%M%S").unwrap_or_default();
    let dst = dir.join(format!("finstats-{tag}-{stamp}.db"));
    match snapshot_into(conn, &dir, &dst, report) {
        Ok(()) => {
            // After the copy, so the copy has no note of itself; `record_version` takes it away when the update is done.
            set_setting(conn, UPDATE_COPY_KEY, &dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())?;
            tracing::info!(
                "update detected ({from} -> {running}); backed up the database to {} before upgrading. If anything looks wrong after this update, stop FinStats, replace {} with that file, and start the previous version, then report the bug.",
                dst.display(),
                path.display()
            );
            prune_snapshots(&dir, PRE_UPDATE_KEEP);
            // The copy is kept either way: at the next start it is there already, and the room is asked for again.
            room()?;
            Ok(())
        }
        Err(e) if pending => bail!(
            "could not back up the database before applying migrations ({from} -> {running}): {e:#}\n\n\
             FinStats will not run migrations without a safety copy, so nothing was changed. Free up disk\n\
             space (the copy needs about as much room as the database) or fix the permissions on {}, then\n\
             start again. To upgrade without a copy anyway, set FINSTATS_SKIP_PREUPDATE_BACKUP=1.",
            dir.display()
        ),
        Err(e) => {
            tracing::warn!("could not back up before the update ({from} -> {running}): {e:#}; continuing, since there is no schema change this time");
            Ok(())
        }
    }
}

/// What a pre-update copy's name says of the version it was taken from: the digits and dots of the stored version and
/// nothing else, since a hand edit can make it anything, a path included.
fn snapshot_tag(stored: Option<&str>) -> String {
    let Some(stored) = stored else { return "pre-1.0.5".into() };
    let tag: String = stored.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
    if tag.chars().any(|c| c.is_ascii_digit()) { tag } else { "unknown".into() }
}

/// A consistent copy of the whole database to `dst` (which must not already exist). `VACUUM INTO`
/// writes a compact, fully-committed snapshot without needing the file closed or a special build feature.
///
/// Written to `<dst>.part` and renamed only once complete: VACUUM INTO writes straight into the file it is given, so a
/// start killed while copying used to leave an empty file under a snapshot's own name, which counted toward the
/// three kept. Whatever such a start left behind is removed first.
fn snapshot_into(conn: &Connection, dir: &Path, dst: &Path, report: crate::servers::Report) -> Result<()> {
    private_dir(dir).with_context(|| format!("creating {}", dir.display()))?;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            if e.file_name().to_str().is_some_and(|n| n.starts_with("finstats-") && n.contains(".db.part")) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let part = dst.with_file_name(format!("{}.part", dst.file_name().and_then(|n| n.to_str()).context("backup path is not valid UTF-8")?));
    let written = part.to_str().context("backup path is not valid UTF-8")?;
    // How far the copy is, said while it is written: the size of what is there, of the size of what is copied.
    let whole = conn.query_row("SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()", [], |r| r.get::<_, i64>(0)).unwrap_or(0).max(1) as u64;
    let copying = std::sync::atomic::AtomicBool::new(true);
    let copied = std::thread::scope(|scope| {
        scope.spawn(|| {
            while copying.load(std::sync::atomic::Ordering::Relaxed) {
                let so_far = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0).min(whole);
                report(crate::servers::Step::Copy, so_far, whole);
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        });
        // The file as it stands, when it can be had whole; else written out by SQLite, which reads through whatever
        // is still beside the file.
        let copied = match copy_as_it_stands(conn, &part) {
            Ok(true) => Ok(()),
            Ok(false) => conn.execute_batch(&format!("VACUUM INTO '{}'", written.replace('\'', "''"))).map_err(anyhow::Error::from),
            Err(e) => Err(e),
        };
        copying.store(false, std::sync::atomic::Ordering::Relaxed);
        copied
    });
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    // On the disk before the update begins: a copy still in memory when the power goes is no copy.
    std::fs::File::open(&part).and_then(|f| f.sync_all()).with_context(|| format!("writing {}", part.display()))?;
    // SQLite makes the file as the umask allows; the copy holds the Jellyfin key and every secret.
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o600)).with_context(|| format!("protecting {}", part.display()))?;
    }
    std::fs::rename(&part, dst).with_context(|| format!("naming {}", dst.display()))?;
    report(crate::servers::Step::Copy, whole, whole);
    Ok(())
}

/// The database's own file copied to `part`, once everything written is in it. One read of the file and one write, in
/// the order they lie on the disk, and where the filesystem can share blocks between two files (Btrfs, XFS, ZFS) no
/// copy at all: `VACUUM INTO` walked every table and index in its own order and built each again, which on a hard disk
/// is the slowest way there is to read a file. `false` when the file cannot be had whole just now (somebody else is
/// reading the database, or it is not a file): the caller has SQLite write the copy out instead.
fn copy_as_it_stands(conn: &Connection, part: &Path) -> Result<bool> {
    let Some(db) = conn.path().filter(|p| !p.is_empty()).map(std::path::PathBuf::from) else { return Ok(false) };
    // Everything written, into the file itself, and what stood beside it emptied. Busy (1) when a reader still needs it.
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    if busy != 0 {
        return Ok(false);
    }
    // The write lock, so that nothing is written while the file is read; readers go on.
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let beside = db.with_file_name(format!("{}-wal", db.file_name().and_then(|n| n.to_str()).unwrap_or_default()));
    let whole = std::fs::metadata(&beside).map(|m| m.len()).unwrap_or(0) == 0;
    let copied = if whole { std::fs::copy(&db, part).map(|_| ()) } else { Ok(()) };
    conn.execute_batch("ROLLBACK")?;
    copied.with_context(|| format!("copying {} to {}", db.display(), part.display()))?;
    Ok(whole)
}

/// Keep only the newest `keep` snapshots; a full copy is large, and the point is recovery from the last
/// upgrade or two, not a museum. Only FinStats' own copies (`finstats-<version>-<stamp>.db`) are counted or removed: a
/// database the owner put beside them is theirs.
fn prune_snapshots(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let ours = |p: &Path| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("finstats-") && n.ends_with(".db"));
    let mut snaps: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| ours(p)).collect();
    if snaps.len() <= keep {
        return;
    }
    snaps.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    for old in &snaps[..snaps.len() - keep] {
        let _ = std::fs::remove_file(old);
    }
}

/// Remember the newest version that has opened this database; never lowers it. The update is done, so the note of the
/// copy it took goes.
fn record_version(conn: &Connection, running: &str) -> Result<()> {
    if get_setting(conn, VERSION_KEY)?.as_deref() != Some(running) {
        set_setting(conn, VERSION_KEY, running)?;
    }
    conn.execute("DELETE FROM settings WHERE key = ?1", [UPDATE_COPY_KEY])?;
    Ok(())
}

pub fn get_setting(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
        .optional()?)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO settings(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

/// LAN, loopback, link-local, CGNAT (Tailscale & friends) and IPv6 ULA count as local.
///
/// The unspecified addresses (`0.0.0.0`, `::`) and the rest of `0.0.0.0/8` count too, and not as a
/// nicety: `connect()` to `0.0.0.0` reaches this machine, so a "public" destination spelled that way
/// is loopback under another name, which is exactly what `notify::must_be_public` is holding shut.
pub fn is_local_ip(ip: &str) -> Option<bool> {
    use std::net::IpAddr;
    let v4_local = |v4: std::net::Ipv4Addr| {
        let o = v4.octets();
        v4.is_private() || v4.is_loopback() || v4.is_link_local() || o[0] == 0 || (o[0] == 100 && (o[1] & 0xC0) == 64)
            || v4.is_multicast() || o[0] >= 240
            // Benchmarking (198.18.0.0/15, where fake-IP DNS answers) and the protocol block (192.0.0.0/24).
            || (o[0] == 198 && (o[1] & 0xFE) == 18) || (o[0] == 192 && o[1] == 0 && o[2] == 0)
    };
    match ip.trim().parse::<IpAddr>().ok()? {
        IpAddr::V4(v4) => Some(v4_local(v4)),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            let v4 = |hi: u16, lo: u16| std::net::Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8);
            // An IPv4 address carried inside IPv6 is that address: mapped, NAT64 (64:ff9b::/96), 6to4 (2002::/16) and the old
            // compatible form (::a.b.c.d) all reach it.
            let carried = match s {
                _ if v6.to_ipv4_mapped().is_some() => v6.to_ipv4_mapped(),
                [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] | [0, 0, 0, 0, 0xffff, 0, hi, lo] => Some(v4(hi, lo)),
                [0x2002, hi, lo, ..] => Some(v4(hi, lo)),
                [0, 0, 0, 0, 0, 0, hi, lo] if (hi, lo) > (0, 1) => Some(v4(hi, lo)),
                _ => None,
            };
            Some(match carried {
                Some(v4) => v4_local(v4),
                // ULA, link-local, the old site-local and NAT64 for local use (64:ff9b:1::/48).
                None => v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80
                    || (s[0] & 0xffc0) == 0xfec0 || (s[0] == 0x64 && s[1] == 0xff9b && s[2] == 1),
            })
        }
    }
}


pub fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// The outcome of work that only derives something from what was just committed (who watched together, `PRAGMA
/// optimize`). Its failure is logged and is not the failure of what was committed, which is `what`: returned as one, a
/// regrouping that could not have the write lock in time made an import read, and be audited, as one that wrote nothing,
/// and left a deleted play without its line in the audit log. Who watched a title together is worked out again when a
/// play of it ends, and of every title at the next import or restore and at the first start of another version.
pub fn after_commit<T, E: std::fmt::Display>(what: &str, derived: std::result::Result<T, E>) -> Option<T> {
    derived.inspect_err(|e| tracing::warn!("{what} is saved, but what is worked out from it afterwards failed and waits for the next time: {e:#}")).ok()
}

/// A database for one test: in memory, every migration run, and foreign keys on, said by name as every connection
/// FinStats opens says it (`Db::open`; the SQLite built in has them on by itself, and a test must not depend on that).
/// Each test module opened and migrated its own.
#[cfg(test)]
pub(crate) fn test_conn() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    for i in 0..MIGRATIONS.len() {
        apply(&c, i, &crate::servers::silent).unwrap();
    }
    c
}

/// For tests: from here on, working out who watched together fails, as it does when the write lock cannot be had in
/// time. Two plays nobody has grouped yet give a regrouping of everything something to write, and a trigger refuses it
/// (a play's group is also cleared as it moves to the trash or back, which is no regrouping and goes through).
#[cfg(test)]
pub(crate) fn regrouping_fails(conn: &Connection) {
    conn.execute_batch(
        "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
           ('live', 'g1', 'carol', 'together', 'Sintel', 'Movie', 1700000000, 1700003600, 3600),
           ('live', 'g2', 'dave',  'together', 'Sintel', 'Movie', 1700000010, 1700003610, 3600);
         CREATE TRIGGER regrouping_fails BEFORE UPDATE OF group_id ON playbacks WHEN NEW.deleted_at IS OLD.deleted_at
         BEGIN SELECT RAISE(ABORT, 'no group can be written'); END;",
    )
    .unwrap();
}

pub use crate::dates::parse_ts;
pub use rusqlite::types::Value as SqlValue;

#[cfg(test)]
mod tests {
    use super::*;

    /// Released migrations are immutable, down to a comment inside one: a database created by a fresh install keeps that
    /// text in `sqlite_master`, and an upgraded one keeps what it ran. The newest release's count and hash are pinned here;
    /// a release that adds migrations moves both forward.
    #[test]
    fn released_migrations_are_never_edited() {
        use sha2::Digest;
        const RELEASED: usize = 47; // 2.5.0
        const HASH: &str = "c04fccb592745e113a7e083d40b58a3703a3bb61936eb9be813b6ba04fe8695f";
        let mut h = sha2::Sha256::new();
        for m in &MIGRATIONS[..RELEASED] {
            h.update(m.as_bytes());
            h.update([0]);
        }
        assert_eq!(hex::encode(h.finalize()), HASH, "a migration a release already ran was edited; add a new one instead");
    }

    /// Theme media (2.5.1) is kept and out of every reading of history, the trash's too. The plays recorded before
    /// FinStats read Jellyfin's mark are marked once by what they have in common: a play FinStats saw itself, of audio
    /// from no library and no show, whose title the library does not hold, as short as a theme song is.
    #[test]
    fn theme_media_is_kept_out_of_history_and_the_plays_from_before_its_mark_are_marked_once() {
        let c = Connection::open_in_memory().unwrap();
        for i in 0..47 {
            apply(&c, i, &crate::servers::silent).unwrap();
        }
        c.execute_batch(
            "INSERT INTO items(id, library_id, type, name, updated_at) VALUES ('1:s1', '1:music', 'Audio', 'Opening', 0);
             INSERT INTO playbacks(id, source, source_id, user_id, user_name, item_id, item_name, item_type, library_id, series_id, runtime_s, started_at, ended_at, duration_s, deleted_at) VALUES
               (1, 'live', NULL, '1:u1', 'alice', '1:t1', 'Theme Song', 'Audio', NULL, NULL, 30, 100, 120, 20, NULL),
               (2, 'live', NULL, '1:u1', 'alice', '1:s1', 'Opening', 'Audio', '1:music', NULL, 30, 200, 230, 30, NULL),
               (3, 'live', NULL, '1:u1', 'alice', '1:p1', 'A Long Talk', 'Audio', NULL, NULL, 3600, 300, 900, 600, NULL),
               (4, 'jellystat', 'js:1', '1:u1', 'alice', '1:t2', 'Theme Song', 'Audio', NULL, NULL, 30, 400, 420, 20, NULL),
               (5, 'live', NULL, '1:u1', 'alice', '1:m1', 'Big Buck Bunny', 'Movie', NULL, NULL, 30, 500, 520, 20, NULL),
               (6, 'live', NULL, '1:u1', 'alice', '1:t3', 'Theme Song', 'Audio', NULL, NULL, NULL, 600, 620, 20, NULL),
               (7, 'live', NULL, '1:u1', 'alice', '1:t4', 'Theme Song', 'Audio', NULL, NULL, 25, 700, 720, 20, 800);",
        )
        .unwrap();
        apply(&c, 47, &crate::servers::silent).unwrap();
        let ids = |sql: &str| -> Vec<i64> { c.prepare(sql).unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect() };
        assert_eq!(ids("SELECT id FROM playbacks WHERE extra_type = 'ThemeSong' ORDER BY id"), [1, 7], "a song in a library, a long one, an imported one, a film and one of no length are no theme songs");
        assert_eq!(ids("SELECT id FROM visible_playbacks ORDER BY id"), [2, 3, 4, 5, 6]);
        assert_eq!(ids("SELECT id FROM trashed_playbacks"), Vec::<i64>::new(), "nor is one in the trash shown there");
        assert_eq!(ids("SELECT COUNT(*) FROM playbacks"), [7], "every row is kept");

        // From here on the collector writes Jellyfin's own mark: theme media of both kinds is out, any other extra is a play.
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, extra_type) VALUES
               (8, 'live', '1:u1', 'alice', '1:v1', 'Backdrop', 'Video', 900, 930, 30, 'ThemeVideo'),
               (9, 'live', '1:u1', 'alice', '1:v2', 'Trailer', 'Video', 950, 1050, 100, 'Trailer');",
        )
        .unwrap();
        assert_eq!(ids("SELECT id FROM visible_playbacks WHERE id > 7"), [9]);
    }

    /// A play in the trash is out of every reading of history (the view) and still there for identity (the table).
    #[test]
    fn a_play_in_the_trash_is_out_of_history_and_still_there_for_identity() {
        let db = Db::open_in_memory().unwrap();
        let c = db.conn().unwrap();
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
               VALUES (1, 'live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 100, 700, 600), (2, 'live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 900, 1500, 600);
             UPDATE playbacks SET deleted_at = 2000 WHERE id = 2;",
        )
        .unwrap();
        let count = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM visible_playbacks"), 1, "the trash is read as history");
        assert_eq!(count("SELECT COUNT(*) FROM playbacks"), 2, "the trash is gone, not kept");
        // A column the table gains later is the view's too: SQLite expands its * when the schema is read.
        assert_eq!(count("SELECT COUNT(deleted_at) FROM playbacks WHERE deleted_at IS NOT NULL"), 1);
    }

    /// The reads of `playbacks` that are about identity, not history, and so see the trash. Each is the table on
    /// purpose; everything else reads `visible_playbacks`, or says `deleted_at` itself. (file, a phrase of the SQL, why)
    const IDENTITY_READS: [(&str, &str, &str); 29] = [
        ("db.rs", "SELECT COUNT(*) FROM playbacks", "how many plays an update's index sorts must hold, the trash too"),
        ("servers.rs", "SELECT EXISTS(SELECT 1 FROM playbacks WHERE {column} < ?1 AND {column} <> '') OR EXISTS", "the update's last look for a play left without its server, the trash too"),
        ("servers.rs", "SELECT MAX(id) FROM (SELECT id FROM playbacks WHERE id >= ?1", "every play gets its server, the trash too, or an undo would bring back an id without one"),
        ("playback.rs", "SELECT 1 FROM playbacks WHERE source_id = ?1", "a file imported again is recognised by its id, trash included, or it comes back"),
        ("playback.rs", "SELECT 1 FROM playbacks WHERE user_id = ?1 AND item_id = ?2 AND started_at = ?3", "the same play from another tracker is that play, trash included"),
        ("playback.rs", "SELECT 1 FROM playbacks WHERE user_id = ?1 AND item_id = ?2 AND started_at BETWEEN ?3 - ?6", "a sitting of a play that is here is that play, trash included"),
        ("import.rs", "SELECT COALESCE(MAX(id), 0) FROM playbacks", "the last row before an import, whatever it is"),
        ("import.rs", "SELECT COUNT(*) FROM playbacks WHERE id > ?1", "the rows an import wrote, none of which can be in the trash yet"),
        ("relink.rs", "WITH RECURSIVE t(id)", "plays in the trash move with their title, so an undo lands on the right item"),
        ("relink.rs", "SELECT p.item_id, p.item_type, COALESCE(MAX(old.name)", "the same: what an orphaned title is called, trash included"),
        ("relink.rs", "SELECT p.item_id, p.series_id, COALESCE(olds.name", "the same, for episodes"),
        ("relink.rs", "SELECT p.id, p.item_id, p.source, p.item_type", "two titles under one Plex key are told apart, trash included, since both move"),
        ("relink.rs", "SELECT 1 FROM playbacks WHERE item_id = ?1", "a title keeps the id it was given, whether or not its plays are in the trash"),
        ("relink.rs", "SELECT item_type, item_name, series_name, season_number, episode_number FROM playbacks WHERE item_id = ?1", "the same: whose a Plex key is"),
        ("tautulli.rs", "SELECT series_name FROM playbacks WHERE series_id = ?1", "the same, for a show's key"),
        ("tautulli.rs", "SELECT 1 FROM playbacks WHERE source_id = ?1", "a viewing imported again is recognised by its id, trash included, or it comes back"),
        ("tautulli.rs", "SELECT user_id, started_at FROM playbacks WHERE source_id = ?1", "the same: whether that id is this viewing or another Tautulli's"),
        ("locate.rs", "SELECT DISTINCT item_id FROM playbacks WHERE item_id = ?1 OR", "every title of one Plex key, the trash among them, since located plays move with it"),
        ("locate.rs", "SELECT MAX(item_type) FROM playbacks WHERE {}", "the type of the plays that are moved, the trash among them"),
        ("collector.rs", "DELETE FROM playbacks WHERE id = ?1", "an accidental click is dropped by its id"),
        ("collector.rs", "DELETE FROM playbacks WHERE active = 1 AND duration_s < ?1", "a play still running cannot be in the trash"),
        ("network.rs", "SELECT DISTINCT remote_ip FROM playbacks WHERE remote_ip IS NOT NULL", "every row is classified, so an undo comes back local or not"),
        ("security.rs", "SELECT remote_ip AS ip FROM playbacks WHERE remote_ip IS NOT NULL", "every address is placed, so an undo comes back with its place"),
        ("sync.rs", "SELECT EXISTS(SELECT 1 FROM playbacks)", "a backup holds the trash too, so the trash alone is something to back up"),
        ("playback.rs", "DELETE FROM playbacks WHERE source <> 'live' AND ( EXISTS (SELECT 1 FROM playbacks k", "duplicates are found across the trash; the caller says which rows may stand for one"),
        ("playback.rs", ") OR EXISTS (SELECT 1 FROM playbacks k WHERE k.user_id = playbacks.user_id", "the same rule's other end"),
        ("playback.rs", "DELETE FROM playbacks WHERE (source <> 'live' OR source_id IS NOT NULL) AND ( EXISTS (SELECT 1 FROM playbacks k", "the same rule, which tells a restored play from one seen here"),
        ("stats.rs", "SELECT user_id FROM playbacks WHERE id = ?1", "whose play is moved to the trash or back out of it, and one in the trash is still theirs"),
        ("backup.rs", "SELECT id FROM playbacks WHERE source_id = ?1", "a play an earlier restore wrote is that play, trash included, and its timeline goes to it"),
    ];

    /// Every SQL string in `src/` (tests left out) that reads the `playbacks` table.
    fn reads_of_playbacks() -> Vec<(String, String)> {
        let mut out = vec![];
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "rs")) {
            let file = entry.file_name().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(entry.path()).unwrap();
            let text = text.split("\n#[cfg(test)]\nmod tests").next().unwrap().to_string();
            let b: Vec<char> = text.chars().collect();
            let mut i = 0;
            while i < b.len() {
                match b[i] {
                    '/' if b.get(i + 1) == Some(&'/') => while i < b.len() && b[i] != '\n' { i += 1 },
                    '\'' if b.get(i + 2) == Some(&'\'') || (b.get(i + 1) == Some(&'\\') && b.get(i + 3) == Some(&'\'')) => i += if b[i + 1] == '\\' { 4 } else { 3 },
                    'r' if matches!(b.get(i + 1), Some('"') | Some('#')) && (i == 0 || !b[i - 1].is_alphanumeric() && b[i - 1] != '_') => {
                        let hashes = b[i + 1..].iter().take_while(|c| **c == '#').count();
                        if b.get(i + 1 + hashes) != Some(&'"') { i += 1; continue; }
                        let start = i + 2 + hashes;
                        let close: String = std::iter::once('"').chain(std::iter::repeat_n('#', hashes)).collect();
                        let rest: String = b[start..].iter().collect();
                        let end = rest.find(&close).unwrap();
                        out.push((file.clone(), rest[..end].to_string()));
                        i = start + rest[..end].chars().count() + close.len();
                    }
                    '"' => {
                        let mut s = String::new();
                        i += 1;
                        while i < b.len() && b[i] != '"' {
                            if b[i] == '\\' { i += 1; }
                            s.push(b[i]);
                            i += 1;
                        }
                        out.push((file.clone(), s));
                        i += 1;
                    }
                    _ => i += 1,
                }
            }
        }
        out.retain(|(_, sql)| {
            let flat = sql.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase();
            ["from playbacks", "join playbacks"].iter().any(|w| flat.match_indices(w).any(|(at, _)| !flat[at + w.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')))
        });
        out
    }

    /// A query added later must not count the trash by accident: it reads `visible_playbacks`, says what it does with
    /// `deleted_at`, or is an identity read named above with its reason.
    #[test]
    fn every_read_of_history_leaves_the_trash_out() {
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let reads = reads_of_playbacks();
        assert!(reads.len() > 5, "the scan found no reads at all: {}", reads.len());
        let unexplained: Vec<String> = reads
            .iter()
            .filter(|(file, sql)| !sql.contains("deleted_at") && !IDENTITY_READS.iter().any(|(f, phrase, _)| f == file && flat(sql).contains(phrase)))
            .map(|(file, sql)| format!("{file}: {}", flat(sql).chars().take(140).collect::<String>()))
            .collect();
        assert!(unexplained.is_empty(), "{} reads of playbacks count the trash; read visible_playbacks, or name one in IDENTITY_READS:\n{}", unexplained.len(), unexplained.join("\n"));
        for (file, phrase, _) in IDENTITY_READS {
            assert!(reads.iter().any(|(f, sql)| *f == file && flat(sql).contains(phrase)), "IDENTITY_READS names a read that is no longer there: {file}: {phrase}");
        }
    }

    /// The data folder and what FinStats makes in it are for its own user alone: they hold the Jellyfin key, every
    /// secret and everybody's history. A folder already there is narrowed, never widened.
    #[test]
    fn folders_finstats_keeps_are_for_its_own_user_alone() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = std::env::temp_dir().join(format!("finstats-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        private_dir(&tmp.join("a/b")).unwrap();
        assert_eq!(mode(&tmp.join("a/b")), 0o700);
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        private_dir(&tmp).unwrap();
        assert_eq!(mode(&tmp), 0o700);
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o500)).unwrap();
        private_dir(&tmp).unwrap();
        assert_eq!(mode(&tmp), 0o500, "a folder was widened");
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o700)).unwrap();
        // A copy taken before an update is the whole database, the key included.
        let c = db_at(1, Some("1.0.0"));
        let dst = tmp.join("snaps").join("finstats-1.0.0-x.db");
        snapshot_into(&c, &tmp.join("snaps"), &dst, &crate::servers::silent).unwrap();
        assert_eq!((mode(&tmp.join("snaps")), mode(&dst) & 0o077), (0o700, 0));
        let db = tmp.join("finstats.db");
        std::fs::write(&db, b"").unwrap();
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o644)).unwrap();
        private_file(&db);
        assert_eq!(mode(&db), 0o600);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn db_at(schema: usize, version: Option<&str>) -> Connection {
        let c = Connection::open_in_memory().unwrap();
        if schema > 0 {
            c.execute_batch(MIGRATIONS[0]).unwrap();
            c.pragma_update(None, "user_version", schema as i64).unwrap();
        }
        if let Some(v) = version {
            set_setting(&c, VERSION_KEY, v).unwrap();
        }
        c
    }

    /// Every key made before permissions (2.5.0) keeps what it could do: a full key everything there was, a calendar key
    /// the calendar. Both as names, so a permission added later is not theirs by itself.
    #[test]
    fn a_key_from_before_permissions_keeps_what_it_could_do() {
        use crate::grants::Grants;
        let c = Connection::open_in_memory().unwrap();
        for m in &MIGRATIONS[..44] {
            c.execute_batch(m).unwrap();
        }
        c.execute_batch(
            "INSERT INTO api_keys(token_hash, user_id, name, scope, created_at, expires_at, last_used_at, last_used_ip)
             VALUES ('h1', 'u1', 'script', 'full', 1, 99, 5, '192.168.1.10'), ('h2', 'u2', 'phone', 'calendar', 2, NULL, NULL, NULL);",
        )
        .unwrap();
        c.execute_batch(MIGRATIONS[44]).unwrap();
        let key = |id: i64| -> (Grants, bool, String, i64, Option<i64>, Option<i64>) {
            c.query_row("SELECT permissions, everyone, token_hash || ip_allow || ip_deny, created_at, expires_at, COALESCE(starts_at, updated_at, rolled_at) FROM api_keys WHERE id = ?1", [id], |r| {
                Ok((Grants::stored(&r.get::<_, String>(0)?), r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
            })
            .unwrap()
        };
        // The twenty-four there were, spelled here and not read from today's code: a permission added since is not among
        // them, and the day one is added this test must not go red with nothing wrong.
        let there_were = [
            "now_playing:read", "activity:edit", "statistics:read", "recap:read", "library:edit", "health:edit", "upcoming:read", "calendar:read",
            "requests:read", "downloads:read", "watchlist:edit", "profile:edit", "notifications:edit", "keys:read", "server:read", "addresses:read",
            "security:edit", "tasks:edit", "settings:edit", "imports:edit", "connections:read", "backups:edit", "audit:read", "access:read",
        ];
        assert_eq!(there_were.len(), 24);
        assert_eq!(key(1), (Grants::parse(there_were).unwrap(), true, "h1[][]".into(), 1, Some(99), None));
        assert_eq!(key(2), (Grants::parse(["calendar:read"]).unwrap(), false, "h2[][]".into(), 2, None, None));
        assert!(key(2).0.is_calendar_alone(), "its address is in somebody's calendar");
        let scope: i64 = c.query_row("SELECT COUNT(*) FROM pragma_table_info('api_keys') WHERE name = 'scope'", [], |r| r.get(0)).unwrap();
        assert_eq!(scope, 0);
        // Nothing said is nothing allowed.
        c.execute_batch("INSERT INTO api_keys(token_hash, user_id, name, created_at) VALUES ('h3', 'u1', 'bare', 1)").unwrap();
        assert_eq!((key(3).0, key(3).1), (Grants::default(), false));
    }

    /// A test's own connection runs under what the server's connections run under: the same schema, and foreign keys
    /// held, so a test cannot keep a row whose parent is gone, which the server refuses.
    #[test]
    fn a_tests_database_holds_what_the_servers_holds() {
        let pragma = |c: &Connection, name: &str| -> i64 { c.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0)).unwrap() };
        let schema = |c: &Connection| -> Vec<String> {
            c.prepare("SELECT type || ' ' || name FROM sqlite_master ORDER BY 1").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
        };
        let (own, served) = (test_conn(), Db::open_in_memory().unwrap());
        let served = served.conn().unwrap();
        assert_eq!((pragma(&own, "foreign_keys"), pragma(&served, "foreign_keys")), (1, 1));
        assert_eq!(schema(&own), schema(&served));
        own.execute_batch("INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES (1, 'live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 100, 700, 600)").unwrap();
        assert!(own.execute("INSERT INTO playback_events(playback_id, at, kind) VALUES (2, 100, 'pause')", []).is_err(), "an event of a play that is not there was kept");
    }

    #[test]
    fn keys_and_an_audit_log_arrive_together() {
        // A long-lived credential without a record of what it did would be a step backwards, so the
        // two tables are one migration.
        let c = test_conn();
        c.execute_batch(
            "INSERT INTO api_keys(token_hash, user_id, name, created_at) VALUES ('h', 'u1', 'laptop', 1);
             INSERT INTO audit(at, kind, user_id, user_name, ip, key_id, target, detail, outcome) VALUES (1, 'key_created', 'u1', 'alice', '192.168.1.10', 1, '1', '{}', 'ok');",
        )
        .unwrap();
        let n: i64 = c.query_row("SELECT COUNT(*) FROM audit a JOIN api_keys k ON k.id = a.key_id", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        for idx in ["idx_api_keys_user", "idx_audit_at", "idx_audit_user"] {
            let t = if idx.starts_with("idx_api") { "api_keys" } else { "audit" };
            let found: i64 = c.query_row(&format!("SELECT COUNT(*) FROM pragma_index_list('{t}') WHERE name = '{idx}'"), [], |r| r.get(0)).unwrap();
            assert_eq!(found, 1, "{idx}");
        }
    }

    #[test]
    fn an_install_that_never_swept_for_relinked_duplicates_is_swept_once() {
        // Re-linking now sweeps only the titles it moved plays onto. An install coming from before the sweep existed
        // (2.0.0) may hold duplicates it never looked for, so the whole history is swept once, here, with the install's
        // own merge window, and with the default one when the settings never named it.
        let last = 25; // the sweep (user_version 26), whatever comes after it
        for (window, kept) in [(Some(30), vec![1, 2, 3]), (None, vec![1, 3])] {
            let c = Connection::open_in_memory().unwrap();
            for m in &MIGRATIONS[..last] {
                c.execute_batch(m).unwrap();
            }
            if let Some(w) = window {
                c.execute("INSERT INTO settings(key, value) VALUES ('settings', ?1)", [format!("{{\"merge_window_s\": {w}}}")]).unwrap();
            }
            c.execute_batch(
                "INSERT INTO playbacks(id, source, source_id, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
                   (1, 'live',      NULL,   'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 1000, 4600, 3600),
                   (2, 'jellystat', 'js:1', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 1100, 4700, 3600),
                   (3, 'jellystat', 'js:2', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 90000, 93600, 3600);",
            )
            .unwrap();
            c.execute_batch(MIGRATIONS[last]).unwrap();
            let left: Vec<i64> = c.prepare("SELECT id FROM playbacks ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            assert_eq!(left, kept, "window {window:?}: 100 s apart is the same play at the default 600, two plays at 30");
        }
    }

    #[test]
    fn a_seek_recorded_before_its_origin_was_kept_gets_one_from_its_label() {
        // A seek used to keep where it came from only in its label ("27:12 → 33:10"), the left side
        // being the position playback was expected at. The rewind heatmap asks of every seek whether
        // it went backwards, so the origin becomes a number once, here, for every seek already kept.
        let c = Connection::open_in_memory().unwrap();
        let last = 20; // migration 21 (numbered from 1), whatever comes after it
        for m in &MIGRATIONS[..last] {
            c.execute_batch(m).unwrap();
        }
        c.execute_batch(
            "INSERT INTO playbacks(id, source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s)
               VALUES (1, 'live', 'u1', 'alice', 'i1', 'Big Buck Bunny', 'Movie', 100, 700, 600);
             INSERT INTO playback_events(playback_id, at, kind, position_s, detail) VALUES
               (1, 100, 'seek', 1990, '27:12 → 33:10'),
               (1, 200, 'seek', 300, '1:02:03 → 5:00'),
               (1, 300, 'seek', 5, '0:40 → 0:05'),
               (1, 400, 'pause', 5, NULL),
               (1, 500, 'seek', 9, 'garbled');",
        )
        .unwrap();
        c.execute_batch(MIGRATIONS[last]).unwrap();
        let from: Vec<Option<i64>> = c
            .prepare("SELECT from_s FROM playback_events ORDER BY id").unwrap()
            .query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        assert_eq!(from, [Some(27 * 60 + 12), Some(3600 + 2 * 60 + 3), Some(40), None, None]);
        let indexed: i64 = c.query_row("SELECT COUNT(*) FROM pragma_index_list('playback_events') WHERE name = 'idx_pbe_kind'", [], |r| r.get(0)).unwrap();
        assert_eq!(indexed, 1, "an aggregate over one kind of event must not read every event");
    }

    #[test]
    fn an_address_that_reaches_this_machine_is_never_public() {
        // The unspecified forms are the point: `connect()` to either reaches this machine, so a
        // notification destination spelled that way would be loopback wearing a public face.
        for local in ["0.0.0.0", "::", "0:0:0:0:0:0:0:0", "0.1.2.3", "127.0.0.1", "10.0.0.1", "192.168.1.10",
                      "172.16.0.1", "169.254.169.254", "100.64.0.1", "::1", "fd00::1", "fe80::1", "::ffff:127.0.0.1", "::ffff:0.0.0.0",
                      // An IPv4 address carried inside IPv6 is that address: NAT64, 6to4 and the old compatible form all reach it.
                      "64:ff9b::a00:1", "64:ff9b::7f00:1", "2002:c0a8:10a::1", "::127.0.0.1", "::10.0.0.1",
                      // Nobody's host: multicast and the broadcast address.
                      "224.0.0.1", "255.255.255.255", "ff02::1",
                      // Never on the public internet, and routed inside some networks: benchmarking (where fake-IP DNS
                      // answers), the protocol block, the reserved block, NAT64 for local use, the old site-local and
                      // the IPv4-translated form.
                      "198.18.0.1", "198.19.255.254", "192.0.0.8", "240.0.0.1", "64:ff9b:1::a00:1", "fec0::1", "::ffff:0:a00:1"] {
            assert_eq!(is_local_ip(local), Some(true), "{local} should be local");
        }
        for public in ["8.8.8.8", "1.1.1.1", "203.0.113.7", "99.64.0.1", "101.64.0.1", "2001:4860:4860::8888", "::ffff:8.8.8.8", "64:ff9b::808:808", "2002:808:808::1"] {
            assert_eq!(is_local_ip(public), Some(false), "{public} should be public");
        }
        for nonsense in ["", "localhost", "not-an-ip", "999.1.1.1"] {
            assert_eq!(is_local_ip(nonsense), None, "{nonsense:?}");
        }
    }

    #[test]
    fn an_update_is_a_populated_database_a_different_version_now_opens() {
        let n = MIGRATIONS.len();
        // Brand new: nothing to protect, whatever the versions say.
        assert!(!is_update(0, None, "1.7.0", n));
        assert!(!is_update(0, Some("1.6.3"), "1.7.0", n));
        // The same version, fully migrated, restarting: not an update.
        assert!(!is_update(n as i64, Some("1.7.0"), "1.7.0", n));
        // A different (newer) binary opening a populated database: an update.
        assert!(is_update(n as i64, Some("1.6.3"), "1.7.0", n));
        // A pending migration is an update even without a version change (a dev adding one).
        assert!(is_update((n - 1) as i64, Some("1.7.0"), "1.7.0", n));
        // A database from before versions were recorded: unknown past, back it up to be safe.
        assert!(is_update(n as i64, None, "1.7.0", n));
    }

    #[test]
    fn versions_compare_as_numbers_not_text() {
        assert!(parse_version("1.10.0") > parse_version("1.9.12"));
        assert_eq!(parse_version("2.0.0-rc.1+build5"), Some((2, 0, 0)));
        assert_eq!(parse_version(" 1.0.4\n"), Some((1, 0, 4)));
        for bad in ["", "1.0", "1.0.0.1", "one.two.three", "v1.0.0"] {
            assert_eq!(parse_version(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn an_older_version_refuses_a_newer_database() {
        let n = MIGRATIONS.len();
        // New, from before versions were recorded, the same version, an upgrade: all start.
        for (schema, stored) in [(0, None), (n, None), (n, Some("1.0.4")), (n - 1, Some("1.0.3")), (n, Some("0.9.12"))] {
            assert!(refuse_downgrade(&db_at(schema, stored), "1.0.4").is_ok(), "{schema} {stored:?}");
        }
        // A newer patch, minor or major, and a schema from the future: none start.
        for (schema, stored) in [(n, Some("1.0.5")), (n, Some("1.1.0")), (n, Some("2.0.0")), (n, Some("1.10.0")), (n + 1, None), (n + 1, Some("1.0.4"))] {
            let err = refuse_downgrade(&db_at(schema, stored), "1.0.4").expect_err(&format!("{schema} {stored:?}")).to_string();
            assert!(err.contains("older FinStats 1.0.4") && err.contains("finstats restore"), "{err}");
        }
        assert!(refuse_downgrade(&db_at(n, Some("1.1.0")), "1.0.4").unwrap_err().to_string().contains("last used by FinStats 1.1.0"));
    }

    #[test]
    fn a_version_nobody_can_read_is_named_as_unreadable_not_as_newer() {
        // Written by hand with JSON quotes, the install refused to start saying it had been "last used by
        // FinStats "2.0.1", and this is the older FinStats 2.0.1", which is true of neither.
        let n = MIGRATIONS.len();
        for stored in ["\"2.0.1\"", "next", ""] {
            let err = refuse_downgrade(&db_at(n, Some(stored)), "2.0.1").expect_err(stored).to_string();
            assert!(!err.contains("older FinStats"), "{err}");
            assert!(err.contains(&format!("[{stored}]")) && err.contains("not a version FinStats can read"), "{err}");
            assert!(err.contains("Nothing was changed") && err.contains("key='app_version'") && err.contains("without quotes"), "{err}");
        }
    }

    #[test]
    fn an_update_snapshots_the_whole_database_before_migrating() {
        let dir = std::env::temp_dir().join(format!("finstats-preupdate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("finstats.db");
        {
            let db = Db::open(&path).unwrap();
            let c = db.conn().unwrap();
            set_setting(&c, "marker", "keep-me").unwrap();
            // Pretend an older FinStats last opened it, so the next open is an update.
            set_setting(&c, VERSION_KEY, "0.1.0").unwrap();
        }
        // Opening as the current (newer) version detects the update and snapshots first.
        let _db = Db::open(&path).unwrap();
        let snaps: Vec<_> = std::fs::read_dir(dir.join("pre-update-backups"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "db"))
            .collect();
        assert_eq!(snaps.len(), 1, "exactly one pre-update snapshot");
        // The snapshot is a real database that still holds the data, and it captured the OLD version,
        // i.e. it was taken before the upgrade rewrote anything.
        let snap = Connection::open(&snaps[0]).unwrap();
        assert_eq!(get_setting(&snap, "marker").unwrap().as_deref(), Some("keep-me"));
        assert_eq!(get_setting(&snap, VERSION_KEY).unwrap().as_deref(), Some("0.1.0"));
        // A plain restart of the same version does not pile up another snapshot.
        drop(_db);
        let _db = Db::open(&path).unwrap();
        let count = std::fs::read_dir(dir.join("pre-update-backups")).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "db")).count();
        assert_eq!(count, 1, "a restart of the same version must not snapshot again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_transaction_holds_the_write_lock_from_its_first_statement() {
        // A deferred transaction that reads before it writes cannot write at all once anybody else has committed in
        // between: SQLITE_BUSY_SNAPSHOT, which no busy timeout waits out. Under the collector's steady writes that
        // failed the group detection after an import (so the import said it failed) and could fail any read-then-write.
        let dir = std::env::temp_dir().join(format!("finstats-txlock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("finstats.db")).unwrap();
        let mut mine = db.conn().unwrap();
        let other = db.conn().unwrap();
        other.busy_timeout(std::time::Duration::ZERO).unwrap();
        let tx = mine.transaction().unwrap();
        let _: i64 = tx.query_row("SELECT COUNT(*) FROM playbacks", [], |r| r.get(0)).unwrap();
        assert!(other.execute("INSERT INTO settings(key, value) VALUES ('between', 'x')", []).is_err(), "another connection committed inside a transaction that had begun");
        tx.execute("INSERT INTO settings(key, value) VALUES ('mine', 'x')", []).unwrap();
        tx.commit().unwrap();
        drop((mine, other, db));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_journal_is_kept_to_a_size_after_a_big_write() {
        // SQLite reuses the write-ahead journal and never shrinks it on its own: after a 120,000-play import it
        // stayed 95 MB for good. journal_size_limit truncates it to this size whenever it is reset.
        let dir = std::env::temp_dir().join(format!("finstats-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("finstats.db")).unwrap();
        for _ in 0..3 {
            let limit: i64 = db.conn().unwrap().query_row("PRAGMA journal_size_limit", [], |r| r.get(0)).unwrap();
            assert_eq!(limit, JOURNAL_LIMIT, "every pooled connection");
        }
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_or_foreign_file_is_refused_at_once_and_left_as_it_was() {
        let dir = std::env::temp_dir().join(format!("finstats-preflight-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let refused = |path: &Path, why: &str| {
            let before = std::fs::read(path).ok();
            let started = std::time::Instant::now();
            let err = format!("{:#}", Db::open(path).err().unwrap_or_else(|| panic!("{why}: opened")));
            assert!(started.elapsed() < std::time::Duration::from_secs(5), "{why}: took {:?} to refuse, and a supervisor sees a hang", started.elapsed());
            assert!(err.contains(&path.display().to_string()) && err.contains("Nothing was changed"), "{why}: the message names neither the file nor what happened to it: {err}");
            assert_eq!(std::fs::read(path).ok(), before, "{why}: the file was changed");
            let wal = path.with_extension("db-wal");
            assert!(!wal.exists() || std::fs::metadata(&wal).unwrap().len() == 0, "{why}: a journal was left beside it");
        };
        // Random bytes, and a FinStats database cut in half: what a failed copy or a full disk leaves.
        let garbage = dir.join("garbage.db");
        std::fs::write(&garbage, (0..300_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect::<Vec<_>>()).unwrap();
        refused(&garbage, "random bytes");
        let cut = dir.join("cut.db");
        drop(Db::open(&cut).unwrap());
        let whole = std::fs::read(&cut).unwrap();
        std::fs::write(&cut, &whole[..whole.len() / 3]).unwrap();
        let _ = std::fs::remove_file(cut.with_extension("db-wal"));
        let _ = std::fs::remove_file(cut.with_extension("db-shm"));
        refused(&cut, "a database cut short");
        // Somebody else's database, which the data folder was pointed at by mistake: never written into.
        let foreign = dir.join("foreign.db");
        Connection::open(&foreign).unwrap().execute_batch("CREATE TABLE notes(id INTEGER PRIMARY KEY, body TEXT); INSERT INTO notes(body) VALUES ('mine');").unwrap();
        refused(&foreign, "another program's database");
        // Read-only (a restored copy that kept the wrong permissions): it can be read, and nothing can be recorded.
        let locked = dir.join("locked.db");
        drop(Db::open(&locked).unwrap());
        let mut perms = std::fs::metadata(&locked).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&locked, perms).unwrap();
        if std::fs::OpenOptions::new().write(true).open(&locked).is_err() {
            refused(&locked, "a read-only file"); // (not provable as root, who may write anything)
        }
        // A new install still starts: no file, or an empty one.
        drop(Db::open(&dir.join("new.db")).unwrap());
        std::fs::write(dir.join("empty.db"), b"").unwrap();
        drop(Db::open(&dir.join("empty.db")).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A database an older FinStats last opened, in a folder of its own, so the next open is an update.
    fn opened_by_an_older_finstats(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("finstats-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("finstats.db");
        let db = Db::open(&path).unwrap();
        let c = db.conn().unwrap();
        set_setting(&c, "marker", "keep-me").unwrap();
        set_setting(&c, VERSION_KEY, "0.1.0").unwrap();
        (dir, path)
    }

    #[test]
    fn only_the_newest_three_snapshots_are_kept_and_nothing_else_in_the_folder_is_touched() {
        let (dir, path) = opened_by_an_older_finstats("snapkeep");
        let snaps = dir.join(PRE_UPDATE_DIR);
        std::fs::create_dir_all(&snaps).unwrap();
        // Three from earlier upgrades, a day apart, and a note of the owner's beside them.
        let day = std::time::Duration::from_secs(86_400);
        let now = std::time::SystemTime::now();
        for (i, name) in ["finstats-0.0.1-a.db", "finstats-0.0.2-b.db", "finstats-0.0.3-c.db"].iter().enumerate() {
            let f = std::fs::File::create(snaps.join(name)).unwrap();
            f.set_modified(now - day * (4 - i as u32)).unwrap();
        }
        std::fs::write(snaps.join("README.txt"), b"mine").unwrap();
        drop(Db::open(&path).unwrap());
        let mut names: Vec<String> = std::fs::read_dir(&snaps).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        // The oldest went; the two after it and the one this upgrade made stayed.
        assert_eq!(names.len(), 4, "{names:?}");
        assert!(!names.contains(&"finstats-0.0.1-a.db".to_string()), "the oldest snapshot was kept: {names:?}");
        assert!(names.contains(&"finstats-0.0.2-b.db".to_string()) && names.contains(&"finstats-0.0.3-c.db".to_string()), "{names:?}");
        assert!(names.iter().any(|n| n.starts_with("finstats-0.1.0-")), "this upgrade's snapshot is missing: {names:?}");
        assert!(names.contains(&"README.txt".to_string()), "a file that is not a snapshot was removed: {names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Only FinStats' own copies are pruned: a database the owner put in the folder is theirs, however old. And a copy's
    /// name takes only the digits and dots of the version it records, which a hand edit could make a path.
    #[test]
    fn only_finstats_own_copies_are_pruned_and_named_from_a_version_alone() {
        let dir = std::env::temp_dir().join(format!("finstats-snapnames-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(10 * 86_400);
        for name in ["kept-by-hand.db", "finstats-0.0.1-a.db", "finstats-0.0.2-b.db"] {
            std::fs::File::create(dir.join(name)).unwrap().set_modified(old).unwrap();
        }
        prune_snapshots(&dir, 1);
        assert!(dir.join("kept-by-hand.db").exists(), "the owner's own database was pruned");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        assert_eq!(snapshot_tag(Some("2.3.1")), "2.3.1");
        assert_eq!(snapshot_tag(Some("2.3.1-rc.1/../../x")), "2.3.1.1....");
        assert_eq!(snapshot_tag(Some("/")), "unknown");
        assert_eq!(snapshot_tag(None), "pre-1.0.5");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_a_safety_copy_no_migration_runs_and_nothing_is_changed() {
        let (dir, path) = opened_by_an_older_finstats("snapfail");
        // One migration still to run, and nowhere to put the copy: the snapshot folder's name is taken by a file.
        let pending = MIGRATIONS.len() as i64 - 1;
        Connection::open(&path).unwrap().execute_batch(&format!("PRAGMA user_version = {pending}")).unwrap();
        std::fs::write(dir.join(PRE_UPDATE_DIR), b"not a folder").unwrap();
        let err = format!("{:#}", Db::open(&path).err().expect("migrated without a safety copy"));
        assert!(err.contains("will not run migrations without a safety copy") && err.contains("nothing was changed"), "{err}");
        assert!(err.contains("FINSTATS_SKIP_PREUPDATE_BACKUP"), "the way out is not named: {err}");
        let c = Connection::open(&path).unwrap();
        let schema: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(schema, pending, "a migration ran anyway");
        assert_eq!(get_setting(&c, VERSION_KEY).unwrap().as_deref(), Some("0.1.0"), "the version was recorded anyway");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// As the version before this one left a database: every migration but the last, and 0.1.0 recorded.
    fn older_schema(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("finstats-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("finstats.db");
        let c = Connection::open(&path).unwrap();
        for m in &MIGRATIONS[..MIGRATIONS.len() - 1] {
            c.execute_batch(m).unwrap();
        }
        c.execute_batch(&format!("PRAGMA user_version = {}", MIGRATIONS.len() - 1)).unwrap();
        set_setting(&c, VERSION_KEY, "0.1.0").unwrap();
        (dir, path)
    }

    #[test]
    fn an_update_that_fails_after_migrating_keeps_the_copy_the_old_version_can_open() {
        // The migrations commit one by one and the version is recorded only at the end, so an update that fails after a
        // migration (an upgrade step, a full disk) is still an update at the next start, and a supervisor restarts it at
        // once. Each start copied the half-updated database again, and three starts pruned away the only copy the
        // previous version could open.
        let (dir, path) = older_schema("snaploop");
        let before = MIGRATIONS.len() as i64 - 1;
        let fails = [crate::upgrade::Step { version: "0.0.1", name: "always-fails", why: "", run: |_| anyhow::bail!("disk full") }];
        for _ in 0..4 {
            let err = format!("{:#}", Db::open_with(&path, &fails).err().expect("the step failed and the start went on"));
            assert!(err.contains("disk full"), "{err}");
        }
        let schemas: Vec<i64> = std::fs::read_dir(dir.join(PRE_UPDATE_DIR))
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "db"))
            .map(|e| Connection::open(e.path()).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap())
            .collect();
        assert!(schemas.contains(&before), "no copy from before the migrations is left: {schemas:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_copy_left_by_an_earlier_update_that_finished_does_not_stand_for_this_one() {
        // A copy under the version this database records, older than its schema, is also what an update from the same
        // version that finished leaves behind (a build of a version that added a migration since): judged by the folder,
        // the next update took no copy at all.
        let (dir, path) = older_schema("snapearlier");
        let before = MIGRATIONS.len() as i64 - 1;
        // As an earlier update of this same 0.1.0 database finished: its copy kept, the database moved on since.
        let snaps = dir.join(PRE_UPDATE_DIR);
        std::fs::create_dir_all(&snaps).unwrap();
        Connection::open(snaps.join("finstats-0.1.0-20200101-000000.db")).unwrap().execute_batch(&format!("PRAGMA user_version = {}", before - 1)).unwrap();
        drop(Db::open(&path).unwrap());
        let ours = std::fs::read_dir(&snaps).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("finstats-0.1.0-")).count();
        assert_eq!(ours, 2, "no copy was taken before this update's migration");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_copy_only_warns_when_nothing_but_the_version_changes() {
        let (dir, path) = opened_by_an_older_finstats("snapwarn");
        std::fs::write(dir.join(PRE_UPDATE_DIR), b"not a folder").unwrap();
        let db = Db::open(&path).expect("a plain version bump refused to start for want of a copy");
        assert_eq!(get_setting(&db.conn().unwrap(), VERSION_KEY).unwrap().as_deref(), Some(env!("CARGO_PKG_VERSION")));
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_snapshot_cut_short_is_never_kept_under_a_snapshots_name() {
        // VACUUM INTO writes straight into the file it is given, so a start killed while copying left an empty
        // `finstats-<version>-<stamp>.db` (and its journal), which SQLite calls a valid empty database, and which
        // counted toward the three kept, pushing a real one out.
        let dir = std::env::temp_dir().join(format!("finstats-snapcut-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pre-update-backups")).unwrap();
        let path = dir.join("finstats.db");
        {
            let db = Db::open(&path).unwrap();
            let c = db.conn().unwrap();
            set_setting(&c, "marker", "keep-me").unwrap();
            set_setting(&c, VERSION_KEY, "0.1.0").unwrap();
        }
        // What a killed start left: the copy it was writing, and that copy's journal.
        let snaps = dir.join("pre-update-backups");
        std::fs::write(snaps.join("finstats-0.1.0-20200101-000000.db.part"), b"").unwrap();
        std::fs::write(snaps.join("finstats-0.1.0-20200101-000000.db.part-journal"), [0u8; 512]).unwrap();
        drop(Db::open(&path).unwrap());
        let names: Vec<String> = std::fs::read_dir(&snaps).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 1, "what a killed snapshot left is still there: {names:?}");
        assert!(names[0].ends_with(".db") && !names[0].contains(".part"), "{names:?}");
        let snap = Connection::open(snaps.join(&names[0])).unwrap();
        assert_eq!(get_setting(&snap, "marker").unwrap().as_deref(), Some("keep-me"), "the snapshot kept does not hold the database");
        drop(snap);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The copy taken before an update is the database's own file, copied as it stands once everything written is in
    /// it: one read of the file and one write, in order, which is what a hard disk does fastest, and no copy at all
    /// where the filesystem can share the blocks. Rewriting the database into the copy (`VACUUM INTO`) read it in the
    /// order of its tables, back and forth across a disk, and built every index again.
    #[test]
    fn the_safety_copy_is_the_databases_own_file_as_it_stands() {
        let tmp = std::env::temp_dir().join(format!("finstats-copy-as-it-stands-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let path = tmp.join("finstats.db");
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;
             CREATE TABLE plays(id INTEGER PRIMARY KEY, title TEXT);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000) INSERT INTO plays SELECT i, 'Big Buck Bunny ' || i FROM n;
             DELETE FROM plays WHERE id % 10 <> 0;",
        )
        .unwrap();
        assert!(std::fs::metadata(tmp.join("finstats.db-wal")).unwrap().len() > 0, "what was written is still beside the file, not in it");
        let dst = tmp.join("snaps").join("finstats-2.4.1-20261216-120000.db");
        snapshot_into(&c, &tmp.join("snaps"), &dst, &crate::servers::silent).unwrap();
        let copy = Connection::open(&dst).unwrap();
        assert_eq!(copy.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(), "ok");
        assert_eq!(copy.query_row("SELECT COUNT(*) || ' ' || MAX(id) FROM plays", [], |r| r.get::<_, String>(0)).unwrap(), "2000 20000", "everything written is in the copy");
        assert_eq!(std::fs::metadata(&dst).unwrap().len(), std::fs::metadata(&path).unwrap().len(), "the file as it stands, room it no longer uses included: nothing was rewritten");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&dst).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(c.query_row("SELECT COUNT(*) FROM plays", [], |r| r.get::<_, i64>(0)).unwrap(), 2000, "and the database goes on as it was");
        assert!(c.execute("INSERT INTO plays VALUES (20001, 'Sintel')", []).is_ok(), "nothing is left locked");

        // Somebody is reading while the copy is taken (another FinStats on the same folder, a tool): what was written
        // cannot all be moved into the file, so the copy is written out by SQLite instead, and is as whole.
        let reader = Connection::open(&path).unwrap();
        reader.execute_batch("BEGIN; SELECT COUNT(*) FROM plays;").unwrap();
        c.execute("INSERT INTO plays VALUES (20002, 'Elephants Dream')", []).unwrap();
        let second = tmp.join("snaps").join("finstats-2.4.1-20261216-120001.db");
        snapshot_into(&c, &tmp.join("snaps"), &second, &crate::servers::silent).unwrap();
        let copy = Connection::open(&second).unwrap();
        assert_eq!(copy.query_row("SELECT COUNT(*) FROM plays", [], |r| r.get::<_, i64>(0)).unwrap(), 2002);
        assert_eq!(copy.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(), "ok");
        drop((reader, copy));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Before the history is rewritten the file is read through in order, when it fits in the memory to spare, and
    /// only then: a file larger than that would be read and forgotten again.
    #[test]
    fn the_database_is_read_through_first_only_when_it_fits_in_memory() {
        let tmp = std::env::temp_dir().join(format!("finstats-read-through-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let path = tmp.join("finstats.db");
        std::fs::write(&path, vec![7u8; 10 << 20]).unwrap();
        let said: std::sync::Mutex<Vec<(crate::servers::Step, u64, u64)>> = std::sync::Mutex::new(vec![]);
        let report = |step, done, of| said.lock().unwrap().push((step, done, of));
        read_through(&path, Some(100 << 20), &report);
        let heard = std::mem::take(&mut *said.lock().unwrap());
        assert_eq!(heard.first(), Some(&(crate::servers::Step::Server, 0, 10 << 20)), "it is part of preparing, and says how much there is");
        read_through(&path, Some(15 << 20), &report);
        assert!(said.lock().unwrap().is_empty(), "twice the file must fit: with less to spare it is left alone");
        read_through(&path, None, &report);
        assert!(said.lock().unwrap().is_empty(), "and where the memory cannot be told");
        read_through(&tmp.join("missing.db"), Some(100 << 20), &report);
        assert!(said.lock().unwrap().is_empty(), "a file that is not there is nothing to read, and no error");
        assert_eq!(mem_available_in("MemTotal:       32000000 kB\nMemFree:  100 kB\nMemAvailable:   20480000 kB\n"), Some(20_480_000 * 1024));
        assert_eq!(mem_available_in("MemTotal: 1 kB\n"), None);
        assert!(mem_available().is_some_and(|m| m > 0));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// An index is sorted in memory when that takes no more than a quarter of what the machine has to spare: written to
    /// the disk and read back, the sorts of four million plays were 4.4 GB more to write, and held in memory on a small
    /// machine ten million would be all the memory it has.
    #[test]
    fn an_index_is_sorted_in_memory_only_when_it_fits() {
        const GB: u64 = 1 << 30;
        assert!(sort_fits_in_memory(4_000_000, Some(6 * GB)), "four million plays, 512 MB, on a machine with 6 GB to spare");
        assert!(sort_fits_in_memory(0, Some(1)));
        assert!(!sort_fits_in_memory(4_000_000, Some(GB)), "the same on a machine with 1 GB to spare is half of it");
        assert!(sort_fits_in_memory(1_000_000, Some(GB)));
        assert!(!sort_fits_in_memory(1, None), "where the memory cannot be told, the sort goes to the disk");
        assert!(!sort_fits_in_memory(u64::MAX, Some(u64::MAX)), "a number too large to multiply is too large");
        // The folder a sort is written in can be named: beside the database, where the room for it was asked for.
        let c = test_conn();
        let dir = std::env::temp_dir();
        c.execute_batch(&format!("PRAGMA temp_store = FILE; PRAGMA temp_store_directory = '{}';", dir.display())).unwrap();
        assert_eq!(c.query_row("PRAGMA temp_store_directory", [], |r| r.get::<_, String>(0)).unwrap(), dir.display().to_string());
        assert!(c.execute_batch("PRAGMA temp_store_directory = '/nonexistent/finstats'").is_err(), "a folder that cannot be written is refused, and the update goes on without");
        c.execute_batch("PRAGMA temp_store_directory = '';").unwrap();
        assert_eq!(c.query_row("PRAGMA temp_store_directory", [], |r| r.get::<_, String>(0)).unwrap_or_default(), "");
    }

    /// An update that rewrites the history keeps what it writes beside the database until it is done, about as much as
    /// the database itself (measured), and it is asked for with room to spare: a tenth more, a quarter of a gigabyte
    /// at the least. Said with both numbers before the database is touched, never found out half way.
    #[test]
    fn an_update_is_refused_room_it_does_not_have_before_anything_is_touched() {
        const GB: u64 = 1 << 30;
        assert_eq!(room_for_a_rewrite(0), HEADROOM_MIN, "an empty database needs only the room to spare");
        assert_eq!(room_for_a_rewrite(GB), GB * REWRITE_KEEPS_TENTHS / 10 + HEADROOM_MIN);
        assert_eq!(room_for_a_rewrite(100 * GB), 100 * GB * REWRITE_KEEPS_TENTHS / 10 + 100 * GB * REWRITE_KEEPS_TENTHS / 100, "a tenth on top once that is more than the least");
        assert!(room_for_a_rewrite(GB) > GB, "more than the database's own size: there is headroom in it");
        assert_eq!(room_for_a_rewrite(4 * GB), 4 * GB + 4 * GB / 10, "a 4 GB database is asked for 4.4 GB");
        assert!(enough_room(GB, Some(room_for_a_rewrite(GB))).is_ok());
        let e = enough_room(GB, Some(GB)).unwrap_err();
        assert_eq!((e.needs, e.free), (room_for_a_rewrite(GB), GB));
        let said = anyhow::Error::from(e).context("before the update");
        assert!(out_of_room(&said), "it is the disk, and the page says so");
        assert_eq!(room_of(&said), Some((room_for_a_rewrite(GB), GB)));
        assert!(format!("{said:#}").contains("Nothing was changed"), "{said:#}");
        assert!(enough_room(GB, None).is_ok(), "where the room cannot be read, the update is tried: it is all or nothing anyway");
        assert!(free_bytes(&std::env::temp_dir()).is_some_and(|free| free > 0), "the room a folder has can be read");
        assert_eq!(free_bytes(Path::new("/nonexistent/finstats")), None);
    }

    #[test]
    fn opening_records_the_version_and_a_refusal_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("finstats-version-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("finstats.db");
        let running = env!("CARGO_PKG_VERSION");

        let db = Db::open(&path).unwrap();
        assert_eq!(get_setting(&db.conn().unwrap(), VERSION_KEY).unwrap().as_deref(), Some(running));
        set_setting(&db.conn().unwrap(), VERSION_KEY, "999.0.0").unwrap();
        drop(db);

        assert!(Db::open(&path).is_err());
        let c = Connection::open(&path).unwrap();
        assert_eq!(get_setting(&c, VERSION_KEY).unwrap().as_deref(), Some("999.0.0"));
        drop(c);

        // An upgrade moves the mark forward.
        Connection::open(&path).unwrap().execute("UPDATE settings SET value = '0.1.0' WHERE key = ?1", [VERSION_KEY]).unwrap();
        let db = Db::open(&path).unwrap();
        assert_eq!(get_setting(&db.conn().unwrap(), VERSION_KEY).unwrap().as_deref(), Some(running));
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
