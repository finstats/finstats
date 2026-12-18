//! Watches what is playing on Jellyfin and turns it into playback rows.
//!
//! A play is written the moment it is first seen (`active = 1`) and refreshed while it
//! runs, so a crash or restart loses at most a few seconds. Time is only counted while
//! the player is not paused, which makes `duration_s` "time actually watched".
//!
//! Two transports, one producer, each doing the half it is good at. The session list arrives either
//! by asking (`GET /Sessions`, on a timer) or by being told (`socket.rs`, pushed); `tick()` cannot
//! tell the difference and does not care: it is handed a list and works out what changed.
//!
//! **Nothing playing: listen.** An idle server has nothing to report, and asking it every few seconds
//! to be told so was almost all the traffic FinStats ever caused. Not one request goes out.
//! **Something playing: ask,** at `active_interval_s`, until the last play ends. A pause, a seek or a
//! track change is only as sharp as the gap between two sightings, and how often a server pushes is
//! its business, not ours; asking is also what ends a play whose client vanished without saying so,
//! since the push carries no `ActiveWithinSeconds`. Reads are compressed, so the busy half is cheap.
//!
//! The moment the socket stops carrying, polling resumes on the very next pass. There is never a gap, because
//! a play that is never seen is lost for good.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::{Value, json};

use crate::db::{self, rusqlite::OptionalExtension, rusqlite::params};
use crate::jellyfin::Jellyfin;
use crate::media::{self, Streams, ticks_to_s, opt_str};
use crate::playback::{PlayEvent, PlayRecord, SEEN_LIVE, insert_events};
use crate::state::App;

/// What a play FinStats recorded itself says it came from.
pub const SOURCE: &str = "live";

const PERSIST_EVERY: Duration = Duration::from_secs(30);
/// While the socket carries and nothing is playing there is nothing to do and nothing to ask for, so
/// the loop only comes round this often to re-read its settings. It costs no request.
const SOCKET_IDLE_WAKE: Duration = Duration::from_secs(60);
/// While the socket carries paused sessions, one read after this much *silence* (no push and no
/// read) in case a push went missing. Silence is what is measured, and a read is as good as a push
/// at ending it: an early attempt restarted the wait on every push alone, so a client that kept reporting its
/// progress while paused reset it for ever and the net never once fell; the next measured it from
/// the last *push* and nothing else, so the first pause after a minute of playing (when the
/// subscription had been off the whole time and no push could have arrived) was already "silent",
/// and since the read it called for reset nothing either, the reads went out as fast as they could be
/// made. 2,625 of them in eight seconds, until a push happened along. Hence `Net` below: every one of
/// the three things that ends silence re-arms the clock, the attempt itself included.
const PAUSED_SAFETY_SILENCE: Duration = Duration::from_secs(60);
/// And one read this often regardless, pushes or no pushes, because a push can also be frequent and
/// wrong. This is the only read an idle server ever makes: it has nothing to be silent about.
const SAFETY_EVERY: Duration = Duration::from_secs(300);
/// However the clocks stand, never two one-shot reads closer together than this. A due time that
/// stays at zero is the shape of the storm above, and this is the floor under it.
const SAFETY_MIN_GAP: Duration = Duration::from_secs(5);
/// How often to ask when everything is paused and there is no socket to be told by. A paused session
/// changes when a person does something, and a person is not a second-by-second event.
const PAUSED_POLL_S: i64 = 15;
/// And how often when nothing is loaded at all and the socket that should be saying so is not there.
/// Never *shorter* than the owner's own idle interval: this slows a broken socket down, it does not
/// speed anything up.
const FALLBACK_IDLE_S: i64 = 30;
/// How many readings in a row must say "every active session is paused" before the socket takes over.
/// At the active interval that is about three seconds, long enough that pausing to fetch a drink and
/// starting again does not change transport twice.
const PAUSE_DEBOUNCE: u32 = 3;
const DEVICE_REFRESH: Duration = Duration::from_secs(300);

/// The plays being tracked that this pass did not see: the ones that ended. `seen` is a set, because searching a list
/// once per tracked play is 100 million comparisons a second at 10,000 streams.
fn ended_keys<'a, K: std::hash::Hash + Eq + Clone + 'a>(tracked: impl Iterator<Item = &'a K>, seen: &std::collections::HashSet<K>) -> Vec<K> {
    tracked.filter(|k| !seen.contains(*k)).cloned().collect()
}

/// Every play that ended in one pass, closed in one transaction (a play too short to keep deleted, the rest given their
/// final numbers and a stop event), and then each title's groups worked out once, not once per play. One call and one
/// detection per play closed 245 plays a second, so a crowd ending together held up the collector for minutes.
fn close_ended(c: &mut crate::db::rusqlite::Connection, finished: &[(i64, PlayRecord, Vec<PlayEvent>)], group_window_s: i64) -> Result<()> {
    let mut titles = std::collections::BTreeSet::new();
    let tx = c.transaction()?;
    for (row_id, rec, unsaved) in finished {
        if rec.duration_s < MIN_KEEP_S {
            tx.execute("DELETE FROM playbacks WHERE id = ?1", [row_id])?;
        } else {
            rec.update_progress(&tx, *row_id)?;
            // What a failed save still held, then the end.
            insert_events(&tx, *row_id, unsaved)?;
            insert_events(&tx, *row_id, &[PlayEvent { at: rec.ended_at, kind: "stop", position_s: rec.position_s, from_s: None, detail: None }])?;
        }
        titles.insert(rec.item_id.clone());
    }
    tx.commit()?;
    for item in titles {
        // Now that their lengths are known: was any of these watched together with someone? The ends are
        // written by now, so a failure here is logged, not returned: a retry would write a second stop.
        if let Err(e) = crate::groups::detect(c, group_window_s, Some(&item)) {
            tracing::warn!("could not look for company on {item}: {e:#}");
        }
    }
    Ok(())
}

/// A play just seen for the first time, as the database has it: a row of its own, or the row of the same viewing
/// continued after a short break, with what that row had already counted.
#[derive(Debug)]
struct Started {
    /// A continued row that needed transcoding stays a transcode, as a play does while it runs (`carry_over`).
    was_transcode: bool,
    row_id: i64,
    started_at: i64,
    watched: f64,
    paused: f64,
    /// (pauses, seeks, where it started) of a continued row.
    counters: Option<(i64, i64, Option<i64>)>,
    /// Whether it plays from home, as its row was written to say (`network::classify`); `None` without an address.
    is_local: Option<bool>,
    /// Whether its person has a picture, so a page asks for none that is not there.
    user_has_image: bool,
}

/// Every play first seen in one pass, written in one transaction: the same person, item and device moments after a play
/// of theirs ended continue that row, anything else is a row of its own, each with a start event. One awaited call per
/// play kept a crowd arriving together waiting on the database, one at a time, while nothing new was read.
fn start_plays(c: &mut crate::db::rusqlite::Connection, plays: Vec<PlayRecord>, now: i64, merge_window_s: i64) -> Result<Vec<Started>> {
    let tx = c.transaction()?;
    let mut out = Vec::with_capacity(plays.len());
    for probe in plays {
        let start = |detail: Option<&str>| PlayEvent { at: now, kind: "start", position_s: probe.position_s, from_s: None, detail: detail.map(str::to_string) };
        let is_local = probe.is_local(&tx)?;
        let user_has_image: bool = tx
            .prepare_cached("SELECT image_tag IS NOT NULL FROM users WHERE id = ?1")?
            .query_row([&probe.user_id], |r| r.get(0))
            .optional()?
            .unwrap_or(false);
        // Same person, same item, same device, moments later: that's one viewing. Only a play FinStats saw (a restored
        // one carries a `restored:` id).
        let resumed = tx
            .prepare_cached(&format!(
                "SELECT id, started_at, duration_s, paused_s, pause_count, seek_count, start_position_s, play_method FROM visible_playbacks
                 WHERE {SEEN_LIVE} AND active = 0 AND user_id = ?1 AND item_id = ?2
                   AND device_id IS ?3 AND ended_at >= ?4
                 ORDER BY ended_at DESC LIMIT 1"
            ))?
            .query_row(params![probe.user_id, probe.item_id, probe.device_id, now - merge_window_s], |r| {
                Ok(Started {
                    was_transcode: r.get::<_, Option<String>>(7)?.as_deref() == Some("Transcode"),
                    row_id: r.get(0)?,
                    started_at: r.get(1)?,
                    watched: r.get::<_, i64>(2)? as f64,
                    paused: r.get::<_, i64>(3)? as f64,
                    counters: Some((r.get(4)?, r.get(5)?, r.get(6)?)),
                    is_local,
                    user_has_image,
                })
            })
            .optional()?
            .filter(|_| merge_window_s > 0);
        if let Some(continued) = resumed {
            tx.execute("UPDATE playbacks SET active = 1 WHERE id = ?1", [continued.row_id])?;
            insert_events(&tx, continued.row_id, &[start(Some("Continued after a short break"))])?;
            out.push(continued);
        } else {
            let row_id = probe.insert(&tx)?.expect("live rows have no source_id and cannot collide");
            insert_events(&tx, row_id, &[start(None)])?;
            out.push(Started { was_transcode: false, row_id, started_at: probe.started_at, watched: 0.0, paused: 0.0, counters: None, is_local, user_has_image });
        }
    }
    tx.commit()?;
    Ok(out)
}

/// Every play whose progress is due in one pass (its numbers so far and what happened since) in one transaction,
/// for the same reason as [`start_plays`].
fn save_progress(c: &mut crate::db::rusqlite::Connection, due: &[(i64, PlayRecord, Vec<PlayEvent>)]) -> Result<()> {
    let tx = c.transaction()?;
    for (row_id, rec, events) in due {
        rec.update_progress(&tx, *row_id)?;
        insert_events(&tx, *row_id, events)?;
    }
    tx.commit()?;
    Ok(())
}

/// (device id, user id, name, client, app version, address) of one device.
type DeviceRow = (String, String, Option<String>, Option<String>, Option<String>, Option<String>);

/// The devices a pass saw that are due a write, in one transaction: one statement each outside a transaction was one
/// commit each, and a crowd's first pass wrote 100,000 of them in a row.
fn remember_devices(c: &mut crate::db::rusqlite::Connection, rows: Vec<DeviceRow>, now: i64) -> Result<()> {
    let tx = c.transaction()?;
    {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO devices(device_id, user_id, device_name, client, app_version, last_ip, first_seen, last_seen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
             ON CONFLICT(device_id, user_id) DO UPDATE SET
                device_name = excluded.device_name, client = excluded.client,
                app_version = excluded.app_version, last_ip = excluded.last_ip, last_seen = excluded.last_seen",
        )?;
        for d in rows {
            stmt.execute(params![d.0, d.1, d.2, d.3, d.4, d.5, now])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// When each device's row was last written, forgetting any not written for longer than [`DEVICE_REFRESH`]: past that
/// an entry decides nothing, and a device id is the app's own word, and one that invented a new id every time would
/// otherwise grow the map for as long as FinStats runs.
fn forget_stale_devices(seen: &mut HashMap<(String, String), Instant>, now: Instant) {
    seen.retain(|_, written| now.saturating_duration_since(*written) <= DEVICE_REFRESH);
}
/// What a new reading of a play takes from the one before it, ahead of comparing the two: identity, start
/// and counters are kept, everything else is the new reading's own.
fn carry_over(prev: &PlayRecord, rec: &mut PlayRecord) {
    rec.started_at = prev.started_at;
    rec.start_position_s = prev.start_position_s;
    rec.pause_count = prev.pause_count;
    rec.seek_count = prev.seek_count;
    if rec.transcode.is_none() {
        // Borrowed details are judged like the reading's own: both streams direct is a remux, not a transcode.
        rec.transcode = prev.transcode.clone();
        rec.play_method = crate::media::effective_play_method(Some(&rec.play_method), rec.transcode.as_ref());
    }
    // Once a play has needed transcoding it stays a transcode in the statistics, and this
    // has to happen *before* the comparison, not after it. Applied after, the kept
    // record said "Transcode" while every reading that followed said what the client had
    // settled back to, so each one looked like a change: one `transcode` event per second
    // for the rest of the play, every one of them reading "DirectPlay: <the old reasons>",
    // a line that contradicts itself and was never true: 144 of them on one play.
    if prev.play_method == "Transcode" {
        rec.play_method = "Transcode".into();
    }
}

/// Plays shorter than this are accidental clicks; they are dropped when they end.
const MIN_KEEP_S: i64 = 2;
/// Reads of the session list that must fail in a row before Jellyfin counts as down. At one a second
/// while something plays, and five seconds apart while nothing does, this is a restart, not a blip.
const JELLYFIN_DOWN_AFTER: u32 = 10;

/// Whether Jellyfin answers: reads failed in a row, and whether somebody was told it is down. Any list
/// that arrives (polled, pushed or a safety read) is an answer.
#[derive(Default)]
struct Reachable {
    failures: u32,
    told_down: bool,
}

struct Failure {
    /// The first of a run, and one a minute after that at a one-second beat.
    log: bool,
    tell_down: bool,
}

#[derive(Default, Debug, PartialEq)]
struct Recovery {
    was_failing: bool,
    /// Somebody was told it was down: tell them it is back.
    tell_back: bool,
}

impl Reachable {
    fn failed(&mut self) -> Failure {
        self.failures += 1;
        let tell_down = self.failures == JELLYFIN_DOWN_AFTER && !self.told_down;
        self.told_down |= tell_down;
        Failure { log: self.failures == 1 || self.failures.is_multiple_of(60), tell_down }
    }

    fn answered(&mut self) -> Recovery {
        Recovery { was_failing: std::mem::take(&mut self.failures) > 0, tell_back: std::mem::take(&mut self.told_down) }
    }
}
/// A position that lands further than this from where steady playback would be is a skip.
const SEEK_TOLERANCE_S: f64 = 20.0;

/// Paused plays that ended, by key: when their session last did anything, as Jellyfin writes it, and when they ended.
type Gone = HashMap<String, (String, Instant)>;

/// A play as its player last told Jellyfin of it.
#[derive(Clone)]
struct Heard {
    /// Jellyfin's `LastPlaybackCheckIn`, compared with itself only: the two clocks need not agree.
    check_in: Option<String>,
    at: Instant,
    wall: i64,
    watched: f64,
    position_s: Option<i64>,
}

/// A player silent for longer than this when its play ends never said it stopped: players report every few seconds, and
/// Jellyfin itself gives one up after five minutes, moving its position on until then.
const SILENT: Duration = Duration::from_secs(240);
/// How long an ended, paused play is remembered, to know it again in a list that still holds it: Jellyfin lets go of one
/// within ten minutes.
const GONE_FOR: Duration = Duration::from_secs(1200);

struct Tracked {
    heard: Heard,
    /// When its session last did anything, as Jellyfin writes it.
    activity: Option<String>,
    row_id: i64,
    rec: PlayRecord,
    watched: f64,
    paused: f64,
    is_paused: bool,
    /// Whether it plays from home, decided when it was first written.
    is_local: Option<bool>,
    /// Whether its person has a picture, read when it started.
    user_has_image: bool,
    last_tick: Instant,
    last_persist: Instant,
    transcode_progress: Option<f64>,
    /// What passes saw that is not written yet. Kept until a write succeeds: the record has already moved on, so a
    /// change seen once is never seen again, and a failed write that took it along lost it.
    unsaved: Vec<PlayEvent>,
}

/// Build a record from one Jellyfin session. `None` when nothing is playing.
fn record_from_session(s: &Value, now: i64) -> Option<PlayRecord> {
    let item = &s["NowPlayingItem"];
    let item_id = crate::ids::from_first(item["Id"].as_str()?);
    let user_id = crate::ids::from_first(s["UserId"].as_str()?);
    let play_state = &s["PlayState"];
    let transcode = media::compact_transcode(&s["TranscodingInfo"]);
    let play_method = media::effective_play_method(play_state["PlayMethod"].as_str(), transcode.as_ref());
    let item_type = item["Type"].as_str().unwrap_or("Unknown").to_string();
    let is_episode = item_type == "Episode";

    Some(PlayRecord {
        source: SOURCE,
        source_id: None,
        active: true,
        user_id,
        user_name: s["UserName"].as_str().unwrap_or("Unknown").to_string(),
        item_id,
        item_name: item["Name"].as_str().unwrap_or("Unknown").to_string(),
        item_type,
        series_id: item["SeriesId"].as_str().map(crate::ids::from_first),
        series_name: opt_str(&item["SeriesName"]).or_else(|| if is_episode { None } else { opt_str(&item["Album"]) }),
        season_id: item["SeasonId"].as_str().map(crate::ids::from_first),
        season_number: crate::playback::index_number(&item["ParentIndexNumber"]).filter(|_| is_episode),
        episode_number: crate::playback::index_number(&item["IndexNumber"]).filter(|_| is_episode),
        started_at: now,
        ended_at: now,
        duration_s: 0,
        paused_s: 0,
        position_s: ticks_to_s(&play_state["PositionTicks"]),
        runtime_s: ticks_to_s(&item["RunTimeTicks"]),
        client: opt_str(&s["Client"]),
        device_name: opt_str(&s["DeviceName"]),
        device_id: opt_str(&s["DeviceId"]),
        app_version: opt_str(&s["ApplicationVersion"]),
        remote_ip: opt_str(&s["RemoteEndPoint"]),
        play_method,
        container: opt_str(&item["Container"]).map(|c| c.split(',').next().unwrap_or_default().to_string()),
        streams: Streams::extract(&item["MediaStreams"], play_state),
        transcode,
        pause_count: 0,
        seek_count: 0,
        start_position_s: ticks_to_s(&play_state["PositionTicks"]),
        extra_type: opt_str(&item["ExtraType"]),
    })
}

/// What a destination is told of a play beginning or ending: nothing of theme media, which a client plays by itself.
fn notice(rec: &PlayRecord, starting: bool, row_id: i64, watched_s: i64) -> Option<crate::notify::Event> {
    (!rec.is_theme_media()).then(|| play_event(rec, starting, row_id, watched_s))
}

/// A play beginning or ending, as the thing a destination is told. The title, the person and the device
/// are the message; the address it came from is a `private_field`, like everywhere else. `watched_s` is how far the
/// play had got: a play resumed within the merge window continues its row, and each start and stop of it is a notice.
fn play_event(rec: &crate::playback::PlayRecord, starting: bool, row_id: i64, watched_s: i64) -> crate::notify::Event {
    let what = match (&rec.series_name, rec.season_number, rec.episode_number) {
        (Some(series), Some(season), Some(episode)) => format!("{series} S{season:02}E{episode:02} · {}", rec.item_name),
        (Some(series), _, _) => format!("{series} · {}", rec.item_name),
        _ => rec.item_name.clone(),
    };
    let device = rec.device_name.clone().or_else(|| rec.client.clone()).unwrap_or_else(|| "an unknown device".into());
    let (kind, title, body) = match starting {
        true => (crate::notify::Kind::PlayStarted, format!("{} started watching", rec.user_name), format!("{what} on {device}.")),
        false => {
            let minutes = (rec.duration_s as f64 / 60.0).round() as i64;
            (crate::notify::Kind::PlayStopped, format!("{} stopped watching", rec.user_name), format!("{what}: {minutes} minute{} on {device}.", if minutes == 1 { "" } else { "s" }))
        }
    };
    let mut event = crate::notify::Event::new(kind, format!("notify:play:{}:{row_id}:{watched_s}", if starting { "start" } else { "stop" }), title, body)
        .about(rec.user_id.clone(), rec.user_name.clone())
        .field("Person", rec.user_name.clone())
        .field("Title", what)
        .field("Device", device)
        .field("How", rec.play_method.clone())
        .link(format!("/items/{}", rec.item_id));
    if let Some(ip) = &rec.remote_ip {
        event = event.private_field("From address", ip.clone());
    }
    event
}

fn live_json(key: &str, t: &Tracked) -> Value {
    let r = &t.rec;
    let st = &r.streams;
    let transcode = r.transcode.as_ref().map(|tc| {
        json!({
            "video_codec": tc["video_codec"], "audio_codec": tc["audio_codec"], "container": tc["container"],
            "is_video_direct": tc["is_video_direct"], "is_audio_direct": tc["is_audio_direct"],
            "hw_accel": tc["hw_accel"], "reasons": tc["reasons"],
            "progress": t.transcode_progress,
        })
    });
    json!({
        "key": key,
        "user_id": r.user_id, "user_name": r.user_name,
        "item_id": r.item_id, "item_name": r.item_name, "item_type": r.item_type,
        "series_id": r.series_id, "series_name": r.series_name,
        "season_number": r.season_number, "episode_number": r.episode_number,
        "image_item_id": if r.item_type == "Episode" { r.series_id.as_ref().unwrap_or(&r.item_id) } else { &r.item_id },
        "position_s": r.position_s, "runtime_s": r.runtime_s,
        "is_paused": t.is_paused,
        "started_at": r.started_at, "watched_s": t.watched.round() as i64,
        "client": r.client, "device_name": r.device_name, "app_version": r.app_version,
        "remote_ip": r.remote_ip, "is_local": t.is_local, "user_has_image": t.user_has_image,
        "play_method": r.play_method,
        "video": media::video_label(st.video_codec.as_deref(), st.width, st.height, st.video_range.as_deref()),
        "audio": media::audio_label(st.audio_codec.as_deref(), st.audio_channels, None),
        "subtitle": media::subtitle_label(st.subtitle_codec.as_deref(), st.subtitle_language.as_deref()),
        "container": r.container, "bitrate": st.bitrate,
        "transcode": transcode,
    })
}

fn clock(total: i64) -> String {
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

fn audio_of(r: &PlayRecord) -> Option<String> {
    media::audio_label(r.streams.audio_codec.as_deref(), r.streams.audio_channels, r.streams.audio_language.as_deref())
}

fn subtitle_of(r: &PlayRecord) -> Option<String> {
    media::subtitle_label(r.streams.subtitle_codec.as_deref(), r.streams.subtitle_language.as_deref())
}

fn transcode_detail(r: &PlayRecord) -> String {
    let reasons: Vec<&str> = r.transcode.as_ref().and_then(|t| t["reasons"].as_array()).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if reasons.is_empty() { r.play_method.clone() } else { format!("{}: {}", r.play_method, reasons.join(", ")) }
}

/// What changed between two sightings of the same play. `dt` is the time between them.
fn diff_events(old: &PlayRecord, new: &mut PlayRecord, was_paused: bool, is_paused: bool, dt: f64, now: i64) -> Vec<PlayEvent> {
    let mut out = vec![];
    let ev = |kind, position_s, detail| PlayEvent { at: now, kind, position_s, from_s: None, detail };

    if let (Some(from), Some(to)) = (old.position_s, new.position_s) {
        let expected = from as f64 + if was_paused { 0.0 } else { dt };
        if (to as f64 - expected).abs() > SEEK_TOLERANCE_S + dt * 0.5 {
            new.seek_count += 1;
            let from = expected.round() as i64;
            out.push(PlayEvent { at: now, kind: "seek", position_s: Some(to), from_s: Some(from), detail: Some(format!("{} → {}", clock(from), clock(to))) });
        }
    }
    if was_paused != is_paused {
        if is_paused {
            new.pause_count += 1;
        }
        out.push(ev(if is_paused { "pause" } else { "resume" }, new.position_s, None));
    }
    let (a_old, a_new) = (audio_of(old), audio_of(new));
    if a_new.is_some() && a_old != a_new {
        out.push(ev("audio", new.position_s, a_new));
    }
    let (s_old, s_new) = (subtitle_of(old), subtitle_of(new));
    if s_old != s_new {
        out.push(ev("subtitle", new.position_s, Some(s_new.unwrap_or_else(|| "Off".into()))));
    }
    if old.play_method != new.play_method || (new.transcode.is_some() && transcode_detail(old) != transcode_detail(new)) {
        out.push(ev("transcode", new.position_s, Some(transcode_detail(new))));
    }
    out
}

/// The seconds between two sightings belong to whichever state the play was *already* in. A gap while
/// paused is paused time however long the gap, which is what lets the socket carry a paused play with
/// a reading only now and then: an hour on pause cannot become an hour of watch time.
pub fn attribute(dt: f64, was_paused: bool) -> (f64, f64) {
    match was_paused {
        true => (0.0, dt),
        false => (dt, 0.0),
    }
}

/// What a session list says is happening: how many sessions have something loaded, and how many of
/// those are actually running. Counted from the list itself, so a pushed one and an asked-for one
/// decide the same thing.
pub fn activity(sessions: &[Value]) -> (usize, usize) {
    let active = sessions.iter().filter(|s| !s["NowPlayingItem"].is_null());
    let playing = active.clone().filter(|s| !s["PlayState"]["IsPaused"].as_bool().unwrap_or(false));
    (active.count(), playing.count())
}

/// What a play is known by from one list to the next: its session and its title. `None` for a session no row could be
/// made of (`record_from_session`: nothing loaded, or nobody it belongs to).
fn session_key(s: &Value) -> Option<String> {
    let item_id = crate::ids::from_first(s["NowPlayingItem"]["Id"].as_str()?);
    s["UserId"].as_str()?;
    let device_id = opt_str(&s["DeviceId"]);
    Some(format!("{}:{}", s["Id"].as_str().unwrap_or(device_id.as_deref().unwrap_or("?")), item_id))
}

/// A paused play that ended and has not stirred since: an older list still holds it, and it is not begun again. One
/// that is running, or being followed, never is.
fn abandoned(key: &str, is_paused: bool, activity: Option<&String>, tracked: &HashMap<String, Tracked>, gone: &Gone) -> bool {
    is_paused && !tracked.contains_key(key) && activity.is_some() && gone.get(key).map(|(a, _)| a) == activity
}

/// What a session list says is happening **as `tick` took it**: `activity`, less the plays it left out (`abandoned`).
/// This is what the transport is decided from. Counted from the list as it came, a pushed list still holding a play
/// the read had dropped said "one loaded, paused" where the read said "nothing loaded": the push took the asking back
/// and the read gave it to the socket again, whose fresh subscription brought the same pushed list at once.
fn loaded(sessions: &[Value], tracked: &HashMap<String, Tracked>, gone: &Gone) -> (usize, usize) {
    let (active, playing) = activity(sessions);
    // Nothing ended while paused lately, which is nearly always: the list is counted as it stands.
    if gone.is_empty() {
        return (active, playing);
    }
    let left_out = sessions
        .iter()
        .filter(|s| {
            let is_paused = s["PlayState"]["IsPaused"].as_bool().unwrap_or(false);
            is_paused && session_key(s).is_some_and(|key| abandoned(&key, is_paused, opt_str(&s["LastActivityDate"]).as_ref(), tracked, gone))
        })
        .count();
    // Each of them is paused, so it was counted as loaded and never as running.
    (active.saturating_sub(left_out), playing)
}

/// Whether Jellyfin should be pushing session lists right now: not while a poll timer is running for
/// a reason, which means while something is playing *and* through the pause debounce that follows it.
/// Subscribing at the start of the debounce is what once had FinStats subscribed and polling at the same
/// moment, the same list arriving twice for three seconds.
///
/// Deliberately *not* "while the collector is in listening mode": listening needs a socket that has
/// proved itself, and an earlier rule made that proof depend on a subscription it had already given up.
pub fn should_subscribe(playing: usize, settling: bool) -> bool {
    playing == 0 && !settling
}

/// What the collector is doing: one of four things, each with the one word the status and the logs say for it
/// (`as_str`). A type and not the word itself, because rules are decided from it (which reads count as made while
/// listening, what `disagrees` holds each mode to): a word misspelt in one of them compiled, and silently stopped the
/// count or the rule.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SessionMode {
    /// Listening, nothing loaded anywhere.
    IdleSocket,
    /// Listening, everything loaded paused for long enough to believe.
    PausedSocket,
    /// Asking, with a usable socket: something is running, or has only just stopped and the debounce is watching.
    PlayingPoll,
    /// Asking, because the socket cannot be used.
    Fallback,
}

impl SessionMode {
    /// The word for it in `/api/status` (`session_mode`) and in the log.
    pub fn as_str(self) -> &'static str {
        match self {
            SessionMode::IdleSocket => "idle_socket",
            SessionMode::PausedSocket => "paused_socket",
            SessionMode::PlayingPoll => "playing_poll",
            SessionMode::Fallback => "fallback",
        }
    }

    /// Is the collector meant to be listening in this mode? The two modes where a read is an exception
    /// rather than the way of working.
    pub fn listening(self) -> bool {
        matches!(self, SessionMode::IdleSocket | SessionMode::PausedSocket)
    }
}

impl std::fmt::Display for SessionMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What the collector is doing, in one word, for the status and the logs. `Mode` is the decision;
/// this is that decision plus why, which is what somebody checking wants to see.
pub fn session_mode(socket_live: bool, mode: Mode, active: usize) -> SessionMode {
    match (socket_live, mode == Mode::Listen, active > 0) {
        // Only a socket that cannot be used is a fallback. Never a step along the way of an ordinary
        // change of transport: an early attempt called the three seconds of pause debounce
        // "fallback", which read as a fault every time anybody paused anything.
        (false, ..) => SessionMode::Fallback,
        (true, true, true) => SessionMode::PausedSocket,
        (true, true, false) => SessionMode::IdleSocket,
        // Asking, with a usable socket: something is running, or has only just stopped running and
        // the debounce is seeing whether it stays that way.
        (true, false, _) => SessionMode::PlayingPoll,
    }
}

/// The beat while asking. Close while something runs; slower when the socket ought to be carrying and
/// is not, because that is a fallback and not the normal way of working; and otherwise the owner's own
/// intervals, untouched, which is what a socket that is carrying leaves them as.
pub fn poll_interval_s(active_s: i64, idle_s: i64, playing: usize, active: usize, fallback: bool) -> i64 {
    match (playing, active, fallback) {
        (1.., ..) => active_s,
        (0, 1.., true) => PAUSED_POLL_S,
        (0, 0, true) => idle_s.max(FALLBACK_IDLE_S),
        (0, 1.., false) => active_s,
        (0, 0, false) => idle_s,
    }
    .clamp(1, 60)
}

// ---------------------------------------------------------------- how often /Sessions may be asked

/// At most this many `/Sessions` reads in any one second, from every caller there is.
const READS_PER_S: usize = 2;
/// And in any one minute. A play is watched at one read a second, which is sixty; the rest is room
/// for a catch-up or a socket check on top of it, and nothing whatever above that.
const READS_PER_MIN: usize = 70;
const A_SECOND: Duration = Duration::from_secs(1);
const A_MINUTE: Duration = Duration::from_secs(60);
/// A word about reads being refused, at most this often: a limiter that shouts is its own storm.
const SUPPRESSED_EVERY: Duration = Duration::from_secs(60);
/// What the collector may be asking in a mode where it is supposed to be listening: the catch-up read
/// and the net, and nothing else. More than this is the machine disagreeing with itself.
const READS_WHILE_LISTENING: u32 = 2;

/// Every `/Sessions` read FinStats makes, from every caller (the beat while something plays, the
/// one-shot net, the catch-up after trusting a subscription, the socket's own consistency check)
/// passes through this one gate. Not because any of them is expected to misbehave, but because
/// a clock that stopped being reset once turned one of them into thousands, and a limiter
/// is the only part of this that is true whatever the state machine believes. It is the floor, not
/// the plan: the plan is above, in `Net`.
struct Reads {
    /// When each read was made, and whether the collector was listening at the time. Only the last
    /// minute is kept, so this is seventy entries at the very most.
    at: Vec<(Instant, bool)>,
    suppressed: u64,
    reported: Option<Instant>,
}

/// One per process, and the only one: two limiters would be no limiter.
static READS: Mutex<Reads> = Mutex::new(Reads::new());

impl Reads {
    const fn new() -> Self {
        Self { at: Vec::new(), suppressed: 0, reported: None }
    }

    fn prune(&mut self, now: Instant) {
        self.at.retain(|(at, _)| now.saturating_duration_since(*at) < A_MINUTE);
    }

    /// How long until a read would be allowed under one window, or `None` if one is now.
    fn free_in(&self, now: Instant, window: Duration, limit: usize) -> Option<Duration> {
        let mut within: Vec<Instant> = self.at.iter().map(|(at, _)| *at).filter(|at| now.saturating_duration_since(*at) < window).collect();
        if within.len() < limit {
            return None;
        }
        within.sort_unstable();
        // The one that has to leave the window before there is room, plus a moment so it really has.
        let free_at = within[within.len() - limit] + window;
        Some(free_at.saturating_duration_since(now) + Duration::from_millis(1))
    }

    /// A slot for one read, or how long until there is one. Refusals are counted, so that a caller
    /// that keeps asking shows up as a number rather than as traffic.
    fn take(&mut self, now: Instant, listening: bool) -> Result<(), Duration> {
        self.prune(now);
        if let Some(wait) = self.free_in(now, A_SECOND, READS_PER_S).or_else(|| self.free_in(now, A_MINUTE, READS_PER_MIN)) {
            self.suppressed += 1;
            return Err(wait);
        }
        self.at.push((now, listening));
        Ok(())
    }

    /// How many reads went out in the last minute: what a packet capture would count.
    fn last_min(&mut self, now: Instant) -> usize {
        self.prune(now);
        self.at.len()
    }

    /// How many of those were made while listening and no longer ago than `since`, which is how the
    /// mode is held to its own promise of asking for next to nothing.
    fn listening_since(&mut self, now: Instant, since: Instant) -> u32 {
        self.prune(now);
        self.at.iter().filter(|(at, listening)| *listening && *at >= since).count() as u32
    }

    /// `Some(n)` when it is time to say how many reads have been refused since the last such word.
    fn report(&mut self, now: Instant) -> Option<u64> {
        if self.suppressed == 0 || self.reported.is_some_and(|at| now.saturating_duration_since(at) < SUPPRESSED_EVERY) {
            return None;
        }
        self.reported = Some(now);
        Some(std::mem::take(&mut self.suppressed))
    }
}

/// Take a slot for one `/Sessions` read, or be told how long until there is one. Every caller goes
/// through here; a refusal is a bug somewhere above, so it is counted and said out loud, once a
/// minute, because the one thing a limiter must not do is make its own noise.
///
/// `mode` is the collector's when the read is its own, and `None` for one made outside its modes (the socket's
/// consistency check), which is never a read made while listening.
pub fn sessions_slot(now: Instant, caller: &'static str, mode: Option<SessionMode>) -> Result<(), Duration> {
    slot(&READS, now, caller, mode)
}

/// [`sessions_slot`] of the gate it is handed: the process's own everywhere but in a test, which owns one, so that a
/// clock it makes up (minutes ahead of the real one) fills no window any other reader of the real gate would meet.
fn slot(gate: &Mutex<Reads>, now: Instant, caller: &'static str, mode: Option<SessionMode>) -> Result<(), Duration> {
    let mut reads = gate.lock().unwrap();
    let out = reads.take(now, mode.is_some_and(SessionMode::listening));
    if let Some(n) = reads.report(now) {
        match mode {
            Some(mode) => tracing::warn!("rate limit hit: {n} /Sessions requests suppressed in {mode} (caller: {caller})"),
            None => tracing::warn!("rate limit hit: {n} /Sessions requests suppressed (caller: {caller})"),
        }
    }
    out
}

/// Read `/Sessions`, waiting for a slot rather than giving one up. For the read that cannot simply be
/// skipped: the socket's consistency check, which is the only thing standing between a pushed list
/// and the first row written from it.
pub async fn sessions_waiting(jf: &Jellyfin, caller: &'static str, mode: Option<SessionMode>) -> Result<Vec<Value>> {
    for _ in 0..4 {
        match sessions_slot(Instant::now(), caller, mode) {
            Ok(()) => return jf.sessions().await,
            Err(wait) => tokio::time::sleep(wait).await,
        }
    }
    anyhow::bail!("too many /Sessions reads are already in flight to make one more")
}

/// How many `/Sessions` reads went out in the last minute. Read straight from the gate, so it is what
/// a capture would show and not what the collector believes it asked for.
pub fn sessions_reads_last_min() -> usize {
    READS.lock().unwrap().last_min(Instant::now())
}

/// How many went out while listening since `since`, for the state machine marking its own work.
fn reads_in_mode(since: Instant) -> u32 {
    let now = Instant::now();
    // `checked_sub` because a monotonic clock is allowed to be younger than a minute.
    let window = now.checked_sub(A_MINUTE).unwrap_or(since);
    READS.lock().unwrap().listening_since(now, since.max(window))
}

// ---------------------------------------------------------------- when the net falls

/// The clocks behind the one-shot read, and the whole of the fix that ended that storm. Two of
/// them, because silence and the five-minute net are different questions:
///
///   * `activity`: when something last happened on this subscription: a push, or a read of our own.
///     A *fresh subscription* is also activity, and that is the part the first version of this
///     lacked. While a play is polled the subscription is off and no push can arrive, so the moment
///     it goes back on, a clock measured from the last push is already a minute stale and asks for
///     a read at once, and then for another, because nothing the read did touched the clock that
///     called for it.
///   * `read`: when FinStats last read `/Sessions`, by any route at all, the beat during a play
///     included. A poll a second ago is better evidence than any net could fetch, so the net is not
///     due; three minutes of playing therefore end in a pause that asks for nothing.
///
/// Every way of ending silence re-arms both where it should, *the attempt itself included*: the read
/// that a due time calls for must reset the clock that called for it, or the due time never moves.
pub struct Net {
    activity: Instant,
    read: Instant,
}

impl Net {
    pub fn new(now: Instant) -> Self {
        Self { activity: now, read: now }
    }

    /// Jellyfin is being asked to push again. A fresh subscription is a fresh silence window: nothing
    /// heard before it says anything about it.
    pub fn subscribed(&mut self, now: Instant) {
        self.activity = now;
    }

    /// A pushed list: the socket is carrying, which is what silence is the absence of.
    pub fn pushed(&mut self, now: Instant) {
        self.activity = now;
    }

    /// A `/Sessions` read of any kind, counted from when it was *begun*. Both clocks: a read answers
    /// the same question a push does, and better. Private, because a read that does not go through
    /// `take_read` is the storm.
    fn read(&mut self, now: Instant) {
        (self.activity, self.read) = (now, now);
    }

    /// **One `/Sessions` read: the gate, and the clocks it must re-arm, in a single call.** These two
    /// drifting apart is exactly what 1.4.11 was: the net asked for a read, and nothing the read did
    /// touched the clock that had called for it, so it asked again, and again, 2,625 times in eight
    /// seconds. Fusing them makes that unrepresentable rather than merely tested: there is no way to
    /// read without re-arming. The *attempt* re-arms, not its answer, so even a refusal waits its turn
    /// instead of coming straight back round.
    fn take_read(&mut self, gate: &Mutex<Reads>, now: Instant, caller: &'static str, mode: SessionMode) -> Result<(), Duration> {
        self.read(now);
        slot(gate, now, caller, Some(mode))
    }

    pub fn silence(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.activity)
    }

    /// When the next one-shot read falls due, `ZERO` meaning now.
    pub fn due(&self, now: Instant, active: usize) -> Duration {
        safety_due(active, now.saturating_duration_since(self.activity), now.saturating_duration_since(self.read))
    }
}

/// When the next one-shot read falls due, `ZERO` meaning now. Silence only counts against something
/// that is paused: an idle server is silent because there is nothing to say, and asking it anyway is
/// the thing the socket exists to stop. Under both, a floor: two reads are never closer together than
/// `SAFETY_MIN_GAP`, whatever the clocks say, because a due time stuck at zero is what a storm is.
pub fn safety_due(active: usize, since_activity: Duration, since_read: Duration) -> Duration {
    let net = SAFETY_EVERY.saturating_sub(since_read);
    let due = match active > 0 {
        true => net.min(PAUSED_SAFETY_SILENCE.saturating_sub(since_activity)),
        false => net,
    };
    due.max(SAFETY_MIN_GAP.saturating_sub(since_read))
}

/// The collector's timing, with no I/O in it: everything one pass decides, from what it has seen
/// and what the clock says. `run()` owns one and every read, push and subscription goes through it,
/// so the same object can be driven through three minutes of playing in a microsecond, which is
/// what the storm needed, and what no test of the arithmetic on its own could have caught.
pub struct Pass<'g> {
    decide: Decide,
    net: Net,
    /// The subscription as the *wire* last had it, because that is the only thing a silence window
    /// may be measured from: asking for one and it reaching Jellyfin are two moments.
    subscribed: bool,
    /// When the last read that was answered began.
    answered: Option<Instant>,
    /// The gate its reads take their slots from.
    gate: &'g Mutex<Reads>,
}

impl Pass<'static> {
    /// On the process's one gate, which is the only way to make one outside this file.
    pub fn new(now: Instant) -> Self {
        Self::on(now, &READS)
    }
}

impl<'g> Pass<'g> {
    /// On a gate of the caller's own: a test's, whose clock is made up.
    fn on(now: Instant, gate: &'g Mutex<Reads>) -> Self {
        Self { decide: Decide::default(), net: Net::new(now), subscribed: false, answered: None, gate }
    }

    /// One session list, pushed or asked for. `tick()` cannot tell which and neither can this.
    pub fn saw(&mut self, active: usize, playing: usize, socket_live: bool) -> Mode {
        self.decide.see(active, playing, socket_live)
    }

    /// Whether Jellyfin should be pushing right now: not while something runs, and not through the
    /// pause debounce that follows it.
    pub fn subscribe(&self, playing: usize) -> bool {
        should_subscribe(playing, self.decide.settling())
    }

    /// What the wire says about the subscription. A fresh one is a fresh silence window: nothing
    /// heard before it says anything about it.
    pub fn subscription(&mut self, now: Instant, on: bool) {
        if on && !self.subscribed {
            self.net.subscribed(now);
        }
        self.subscribed = on;
    }

    /// A pushed list: the socket is carrying, which is what silence is the absence of.
    pub fn pushed(&mut self, now: Instant) {
        self.net.pushed(now);
    }

    /// A read begun at `at` has been answered.
    pub fn answered(&mut self, at: Instant) {
        self.answered = Some(at);
    }

    /// Whether a list heard at `at` is news: one from before the last read began is an older picture than its answer. One
    /// heard while the read was on its way is kept, since Jellyfin pushes a change once and it may not be in the answer.
    pub fn is_news(&self, at: Instant) -> bool {
        self.answered.is_none_or(|read| at >= read)
    }

    /// When the next one-shot read falls due, `ZERO` meaning now.
    pub fn due(&self, now: Instant, active: usize) -> Duration {
        self.net.due(now, active)
    }

    pub fn silence(&self, now: Instant) -> Duration {
        self.net.silence(now)
    }

    /// The only way to read `/Sessions` from the loop: see `Net::take_read`.
    pub fn take_read(&mut self, now: Instant, caller: &'static str, mode: SessionMode) -> Result<(), Duration> {
        self.net.take_read(self.gate, now, caller, mode)
    }
}

/// A disagreement is only worth a word when it lasts: asking the socket to stop and the stop reaching
/// the wire are two moments, and in between the picture is briefly, harmlessly inconsistent.
const SETTLE: Duration = Duration::from_secs(2);
/// How long a change of transport may take to reach the wire before it is published anyway.
const SETTLE_WIRE: Duration = Duration::from_millis(500);

/// One write of the whole picture, and the state machine marking its own work.
fn publish(app: &App, mut now: Published, mode_since: &mut i64, mode_at: &mut Instant, bad_since: &mut Option<Instant>) {
    {
        let mut st = app.collector.write().unwrap();
        if st.session_mode != now.session_mode.as_str() {
            (*mode_since, *mode_at) = (db::now(), Instant::now());
            // A mode answers for what it asks for itself. The minute of one-a-second reads behind a
            // pause belongs to the play that has just ended, not to the listening that follows it.
            now.reads_in_mode = 0;
        }
        (st.session_mode, st.socket_connected, st.socket_subscribed) = (now.session_mode.as_str(), now.socket_connected, now.socket_subscribed);
        (st.poll_interval_s, st.mode_since) = (now.poll_interval_s, *mode_since);
    }
    match disagrees(&now) {
        None => *bad_since = None,
        Some(what) => {
            let since = *bad_since.get_or_insert_with(Instant::now);
            if since.elapsed() > SETTLE {
                tracing::warn!("the collector disagrees with itself: {what}");
                *bad_since = Some(Instant::now());
            }
        }
    }
}

/// Everything the state machine has decided, as one picture. Written in a single lock so that no
/// request can catch it half-applied: a mode of "listening" with a poll timer still running would
/// be a lie for however many microseconds it lasted.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Published {
    pub session_mode: SessionMode,
    pub socket_connected: bool,
    pub socket_subscribed: bool,
    /// The beat actually running, in seconds; `None` while nothing is being asked for. A safety read
    /// is not a beat (it is one read in case a push went missing), so it does not appear here.
    pub poll_interval_s: Option<i64>,
    /// `/Sessions` reads made while listening since this mode began, or in the last minute, whichever
    /// is the shorter time. Counted from the gate every read goes through, so it is what went out on
    /// the wire; the reads of the mode before this one are not this mode's to answer for.
    pub reads_in_mode: u32,
}

/// What must be true of that picture, checked against itself. This is the state machine marking its
/// own work: each rule is a thing that would show up on the wire if it were wrong.
pub fn disagrees(p: &Published) -> Option<String> {
    let says = |what: &str| Some(format!("{what} (mode {}, connected {}, subscribed {}, poll {:?})", p.session_mode, p.socket_connected, p.socket_subscribed, p.poll_interval_s));
    use SessionMode::{Fallback, PlayingPoll};
    let listening = p.session_mode.listening();
    match p.session_mode {
        _ if listening && !p.socket_connected => says("listening without a connection"),
        _ if listening && !p.socket_subscribed => says("listening without a subscription"),
        _ if listening && p.poll_interval_s.is_some() => says("listening and polling at once"),
        // Listening means the net and the catch-up, and nothing else. The storm made 2,625 reads in the
        // eight seconds after a pause and said `paused_socket, poll null` throughout, every word of
        // it true and the whole of it wrong: nothing published counted what was actually going out.
        _ if listening && p.reads_in_mode > READS_WHILE_LISTENING => says(&format!("listening, and asking anyway ({} reads of /Sessions)", p.reads_in_mode)),
        PlayingPoll if p.socket_subscribed => says("polling a play while still subscribed: the same list would arrive twice"),
        // The general form of it. A safety read is one request and not a beat, so it never shows here.
        _ if p.socket_subscribed && p.poll_interval_s.is_some() && p.session_mode != Fallback => says("subscribed and polling at the same time"),
        PlayingPoll if p.poll_interval_s.is_none() => says("playing, and asking for nothing"),
        Fallback if p.poll_interval_s.is_none() => says("fallen back to polling, and not polling"),
        _ => None,
    }
}

/// Which transport should be carrying.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Ask for the list. Something is running, and how sharp a pause or a seek is depends on the gap
    /// between two sightings.
    Poll,
    /// Let Jellyfin push it. Either nothing is loaded anywhere, or everything that is has been paused
    /// long enough to believe, and a paused session is exactly what a server has nothing to say about.
    Listen,
}

/// The mode, from one session list at a time. Holds only the debounce count, so it can be tested by
/// feeding it the readings of an evening.
#[derive(Default)]
pub struct Decide {
    all_paused_for: u32,
}

impl Decide {
    /// Is a pause being watched to see whether it lasts? Polling continues throughout, so the
    /// subscription stays off and the mode stays `playing_poll`.
    pub fn settling(&self) -> bool {
        (1..PAUSE_DEBOUNCE).contains(&self.all_paused_for)
    }
}

impl Decide {
    /// One reading. `socket_live` because listening is only on offer while the socket carries.
    pub fn see(&mut self, active: usize, playing: usize, socket_live: bool) -> Mode {
        if playing > 0 {
            // Somebody is watching, whoever else has paused.
            self.all_paused_for = 0;
            return Mode::Poll;
        }
        if active == 0 {
            self.all_paused_for = 0;
            return if socket_live { Mode::Listen } else { Mode::Poll };
        }
        self.all_paused_for = self.all_paused_for.saturating_add(1);
        match socket_live && self.all_paused_for >= PAUSE_DEBOUNCE {
            true => Mode::Listen,
            false => Mode::Poll,
        }
    }
}

/// A name somebody chose, as it may go into the log: a control character is written as its escape, so a line break in a
/// device's name cannot start a line of its own.
pub(crate) fn for_log(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { c.escape_default().to_string() } else { c.to_string() }).collect()
}

/// Who started watching again, for the line in the log.
fn resumed_by(sessions: &[Value]) -> String {
    sessions
        .iter()
        .find(|s| !s["NowPlayingItem"].is_null() && !s["PlayState"]["IsPaused"].as_bool().unwrap_or(false))
        .map(|s| format!("{}/{}", for_log(s["UserName"].as_str().unwrap_or("somebody")), for_log(s["NowPlayingItem"]["Name"].as_str().unwrap_or("something"))))
        .unwrap_or_else(|| "somebody".into())
}

/// The socket stopped carrying: it said why, or (`None`) its task ended and there is nothing left to hear it from.
/// Either way it is not live, in whichever half of the loop the word arrives: heard while polling, a socket whose
/// task had ended was still called live, and the one opened in its place was listened to before it had proved
/// anything.
///
/// Said once per spell, at the level of a thing that fixed itself, and only about a socket that *was* carrying: one
/// that has not proved itself yet has already said so in its own words. Worth saying even while a play is being
/// asked for anyway: once the play ends there is nothing left to hear it from, and a socket that dies quietly is how
/// 1.4.0 hid for a day.
fn socket_down(why: Option<crate::socket::Why>, socket_live: &mut bool, socket_error: &mut Option<crate::socket::Why>, active: usize, playing: usize) {
    if let Some(why) = why {
        if socket_error.as_ref() != Some(&why) && *socket_live {
            match active > 0 && playing == 0 {
                true => tracing::info!("socket lost while paused ({why}) → catch-up poll, then every {PAUSED_POLL_S}s"),
                false => tracing::info!("Jellyfin is no longer pushing what is playing ({why}); checking on a timer again"),
            }
        }
        *socket_error = Some(why);
    }
    *socket_live = false;
}

/// Where one pass got its session list.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// Pushed by Jellyfin: the socket's business is that something started or stopped.
    Push,
    /// A single read while listening: the net under a push that never came, or the catch-up that
    /// follows trusting a subscription. Not a beat, and never the transport.
    Safety,
    /// Asked for, because something is playing, or because there is no socket to be told by.
    Poll,
}

pub async fn run(app: App) {
    // Anything still flagged active belongs to a previous process.
    if let Err(e) = app
        .db
        .call(|c| {
            c.execute("DELETE FROM playbacks WHERE active = 1 AND duration_s < ?1", [MIN_KEEP_S])?;
            c.execute("UPDATE playbacks SET active = 0 WHERE active = 1", [])?;
            Ok(())
        })
        .await
    {
        tracing::error!("could not reset active plays: {e:#}");
    }

    let mut tracked: HashMap<String, Tracked> = HashMap::new();
    let mut devices_seen: HashMap<(String, String), Instant> = HashMap::new();
    let mut gone = Gone::new();
    // Told before a restart that it does not answer: this process owes the "answering again" ("Notifications" 28).
    let mut reach = Reachable { told_down: crate::notify::told_down(&app, "Jellyfin").await, ..Default::default() };
    let mut sock: Option<crate::socket::Handle> = None;
    // The socket said it is carrying. Not "a session list arrived lately": Jellyfin sends one when
    // something changes and nothing at all in between, so on a quiet evening the two are opposites.
    let mut socket_live = false;
    // A pushed list that arrived while this loop was doing something else, kept for the next pass.
    let mut pending: Option<Vec<Value>> = None;
    // Which transport should carry, and what the last list said. Both persist between passes: in
    // listening mode a reading only arrives when Jellyfin has something to say, which while everything
    // is paused can be a long time.
    let mut mode = Mode::Poll;
    let mut mode_since = db::now();
    let mut mode_at = Instant::now();
    let mut bad_since: Option<Instant> = None;
    // Everything this loop decides about time: the mode, the subscription, and the clocks the
    // one-shot read hangs on. Reads go through it, which is the only way they re-arm.
    let mut pass = Pass::new(Instant::now());
    // Carrying on trust rather than on a pushed list; the first real push is held against it.
    let mut trusted_unproven = false;
    let (mut active, mut playing) = (0usize, 0usize);
    let mut socket_error: Option<crate::socket::Why> = None;
    // Somebody has been told Jellyfin is not answering, and is owed the news that it is again.
    let mut socket_for: Option<String> = None;

    loop {
        let settings = app.settings();
        let Some(jf) = app.jellyfin() else {
            (sock, socket_live) = (None, false);
            tokio::select! {
                _ = app.wake.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(5)) => {}
            }
            continue;
        };

        // There is always a socket. Being told what is playing is how FinStats collects; asking is
        // the half of it that a play deserves while it runs, not a mode of its own to switch to. A
        // socket belongs to the server it was opened against, so pointing FinStats at another
        // Jellyfin drops the old one rather than leaving it talking to the wrong machine.
        if sock.is_some() && socket_for.as_deref() != Some(jf.base()) {
            (sock, socket_live, socket_error, socket_for) = (None, false, None, None);
        }
        if sock.is_none() {
            sock = Some(crate::socket::spawn(jf.clone()));
            socket_for = Some(jf.base().to_string());
            socket_error = None;
        }

        // Subscribed unless something is actually running. **Not** "unless the collector is in
        // listening mode": that was the bug this rule exists for. Listening needs the socket to
        // have proved itself, proof is the list Jellyfin sends when subscribed to, and unsubscribing
        // before it arrives meant it never did: the fallback latched for good, on exactly the idle
        // server the socket is for. While something plays the pushes are a second copy of what is
        // already being asked for, uncompressed, so those are the only moments worth silence.
        if let Some(handle) = sock.as_ref() {
            handle.listen(pass.subscribe(playing));
        }

        // A subscription that has just gone back on starts its silence window here. Watched on the
        // wire rather than on what was asked for, so a reconnection that re-sends `SessionsStart` of
        // its own counts too. Without this the first pause after a minute of playing looks like a
        // minute of silence the instant it begins (the socket was unsubscribed for all of it), and
        // the net falls at once and then again and again, which is the storm this is the guard against.
        pass.subscription(Instant::now(), sock.as_ref().is_some_and(|h| h.subscribed()));

        // Each transport where it is the better one. **Nothing playing**: listen. An idle server has
        // nothing to report, and asking it every few seconds to be told so was most of the traffic
        // FinStats ever caused. **Something playing**: ask, at `active_interval_s`. That is where the
        // detail lives: a pause, a seek or a track change is only as sharp as the gap between two
        // sightings, and no push cadence is ours to promise. Every read is compressed, so the
        // busy half is also the cheap half. It also means the poll that ends a play whose client
        // vanished is simply the next poll: the push carries no `ActiveWithinSeconds`, but nothing
        // that is playing is ever judged by the push alone.
        // The mode is decided from session lists; a socket that has gone means polling whatever it said.
        let on_socket = socket_live && mode == Mode::Listen;
        let mut forget_socket = false;
        // Published before anything can block, and again after the list is in: a pass can wait a
        // minute for a push, and the picture must be true for every second of that.
        let beat = poll_interval_s(settings.active_interval_s, settings.idle_interval_s, playing, active, !socket_live);
        fn seen(sock: &Option<crate::socket::Handle>, live: bool, mode: Mode, active: usize, beat: i64, reads: u32) -> Published {
            Published {
                session_mode: session_mode(live, mode, active),
                socket_connected: sock.as_ref().is_some_and(|h| h.connected()),
                socket_subscribed: sock.as_ref().is_some_and(|h| h.subscribed()),
                poll_interval_s: (!(live && mode == Mode::Listen)).then_some(beat),
                reads_in_mode: reads,
            }
        }
        // What this pass would call itself, before the list is in: the gate is told which mode a read
        // is made in, and the log says so when it has to refuse one.
        let mode_now = session_mode(socket_live, mode, active);
        publish(&app, seen(&sock, socket_live, mode, active, beat, reads_in_mode(mode_at)), &mut mode_since, &mut mode_at, &mut bad_since);

        // A list that arrived while the poller was sleeping is this pass's picture; one left over from
        // before the socket went down is not, and a poll is about to fetch a better one anyway.
        let step: Option<(Source, Result<Vec<Value>>)> = match (on_socket, pending.take()) {
            (true, Some(sessions)) => Some((Source::Push, Ok(sessions))),
            (false, _) => match pass.take_read(Instant::now(), "poll", mode_now) {
                // A read of our own answers what a push would have said, and more recently: the beat
                // during a play is why a pause that follows three minutes of it asks for nothing at
                // all for the next minute.
                Ok(()) => Some((Source::Poll, read_sessions(&jf, &mut pass).await)),
                // Over budget, which above this line means a bug. Wait out the gate rather than
                // spinning on it; one missed second of a play is a gap, and a gap is only ever
                // attributed to the state the play was already in.
                Err(wait) => {
                    tokio::time::sleep(wait).await;
                    None
                }
            },
            (true, None) => {
                let handle = sock.as_mut().expect("a live socket means there is a socket");
                // When the next one-shot read falls due: after a spell of complete silence with
                // something paused, or on the plain five-minute net, whichever comes first. Neither
                // is a beat (`poll_interval_s` stays null); they are single reads.
                let due = pass.due(Instant::now(), active);
                let wait = due.min(SOCKET_IDLE_WAKE);
                tokio::select! {
                    event = handle.recv() => match event {
                        Some(crate::socket::Event::Snapshot { list, heard }) => {
                            pass.pushed(Instant::now());
                            pass.is_news(heard).then_some((Source::Push, Ok(list)))
                        }
                        Some(crate::socket::Event::Trusted) => None, // already carrying
                        Some(crate::socket::Event::Alive) => {
                            // Nothing has changed, and Jellyfin has just said so: the picture stands.
                            let mut st = app.collector.write().unwrap();
                            (st.connected, st.last_poll_at, st.error) = (true, db::now(), None);
                            None
                        }
                        Some(crate::socket::Event::Down(why)) => {
                            socket_down(Some(why), &mut socket_live, &mut socket_error, active, playing);
                            None
                        }
                        None => {
                            forget_socket = true;
                            socket_down(None, &mut socket_live, &mut socket_error, active, playing);
                            None
                        }
                    },
                    _ = tokio::time::sleep(wait) => match due.is_zero() {
                        true => {
                            // One call, so that the attempt re-arms the clocks whatever the gate
                            // answers: a net that only falls again once something *else* happens is a
                            // net that falls for ever.
                            let silence = pass.silence(Instant::now());
                            match pass.take_read(Instant::now(), "safety", mode_now) {
                                Ok(()) => {
                                    tracing::debug!("safety poll: {active} loaded, none running, {}s of silence", silence.as_secs());
                                    Some((Source::Safety, read_sessions(&jf, &mut pass).await))
                                }
                                Err(_) => None,
                            }
                        }
                        false => None, // only so the settings are read again now and then
                    },
                    _ = app.wake.notified() => None,
                }
            }
        };

        if forget_socket {
            sock = None;
        }

        let Some((source, result)) = step else { continue };

        match result {
            Ok(sessions) => {
                let recovery = reach.answered();
                if recovery.was_failing {
                    tracing::info!("connection to Jellyfin restored");
                }
                if let Err(e) = tick(&app, &mut tracked, &mut devices_seen, &mut gone, &sessions, settings.merge_window_s, settings.group_window_s).await {
                    tracing::error!("collector tick failed: {e:#}");
                }
                // What this list means for the transport. Every reading decides, pushed or asked for.
                let was = session_mode(socket_live, mode, active);
                (active, playing) = loaded(&sessions, &tracked, &gone);
                mode = pass.saw(active, playing, socket_live);
                let now_mode = session_mode(socket_live, mode, active);
                // The change of transport happens here, in order, before it is published: the asking
                // has stopped by the time this pass ends, so the subscription goes out now and the new
                // state is written only once the wire agrees with it. A mode announced before its
                // frame has been sent is a mode that is not true yet.
                if was != now_mode
                    && let Some(handle) = sock.as_ref()
                {
                    let want = pass.subscribe(playing);
                    handle.listen(want);
                    if !handle.settled(want, SETTLE_WIRE).await {
                        tracing::debug!("the socket did not {} within {:?}", if want { "subscribe" } else { "go quiet" }, SETTLE_WIRE);
                    }
                }
                // One line per change of state, with the reason. "fallback" says nothing here: it is
                // announced where it is decided, by the socket going down or failing to prove itself.
                if trusted_unproven && source == Source::Push {
                    trusted_unproven = false;
                    if was != now_mode {
                        tracing::info!("the first pushed list says {now_mode}, where the catch-up read said {was}; following the push");
                    }
                }
                if source == Source::Safety && was != now_mode {
                    tracing::info!("safety poll: {active} loaded, {playing} running → {now_mode}");
                }
                match (was == now_mode, now_mode) {
                    (true, _) | (_, SessionMode::Fallback) => {}
                    (_, SessionMode::PlayingPoll) => tracing::info!("session {} resumed → polling again", resumed_by(&sessions)),
                    (_, SessionMode::PausedSocket) => tracing::info!("all sessions paused ({active}) for {PAUSE_DEBOUNCE} readings → listening on the socket"),
                    (_, SessionMode::IdleSocket) => tracing::info!("no active sessions → idle on the socket"),
                }
                let beat = poll_interval_s(settings.active_interval_s, settings.idle_interval_s, playing, active, !socket_live);
                publish(&app, seen(&sock, socket_live, mode, active, beat, reads_in_mode(mode_at)), &mut mode_since, &mut mode_at, &mut bad_since);
                {
                    let mut st = app.collector.write().unwrap();
                    st.connected = true;
                    st.error = None;
                    st.last_poll_at = db::now();
                    st.active_sessions = tracked.len();
                    // A safety read is made *while* listening, so it is not the transport changing.
                    st.transport = if source == Source::Poll { "poll" } else { "socket" };
                    st.socket_live = socket_live;
                    // While something plays the list comes from a poll and the socket is still carrying:
                    // only a socket that is *not* carrying has anything to explain.
                    st.socket_error = socket_error.clone();
                }
                // It is answering again, and somebody was told it was not.
                if recovery.tell_back {
                    crate::notify::service_state(&app, "Jellyfin", "the server everything comes from", None).await;
                }
            }
            Err(e) => {
                let failure = reach.failed();
                if failure.log {
                    tracing::warn!("cannot read sessions from Jellyfin: {e:#}");
                }
                // Not a blip: a reachable Jellyfin is the one thing FinStats cannot do without, and a
                // play that is never seen cannot be backfilled later.
                if failure.tell_down {
                    crate::notify::service_state(&app, "Jellyfin", "the server everything comes from", Some(&format!("{e:#}"))).await;
                }
                let mut st = app.collector.write().unwrap();
                st.connected = false;
                st.error = Some(format!("{e:#}"));
                st.transport = "poll";
                st.socket_live = socket_live;
                st.socket_error = socket_error.clone();
            }
        }

        // The socket branch has already waited inside its own select; only the timer sleeps here.
        // Close watching while something plays (pauses, seeks and track switches are caught as they
        // happen), a slower beat while nothing does. The idle beat is also how late a new play can be
        // noticed, which is watch time lost, so it stays short. Only an unreachable Jellyfin backs off
        // (up to a minute).
        if !on_socket {
            // Something running is watched closely. Otherwise this is the fallback: the socket ought to
            // be carrying and is not, so the beat is slower than a second: a paused play changes when
            // a person does something, and an idle server is why the socket exists. It is never
            // hurried past the owner's own intervals, only slowed.
            let base = poll_interval_s(settings.active_interval_s, settings.idle_interval_s, playing, active, !socket_live) as u64;
            let wait = Duration::from_secs(if reach.failures > 0 { (base * reach.failures.min(12) as u64).min(60) } else { base });
            // A socket that comes back must be heard while FinStats is polling, or it never gets a
            // second chance: this is the only place a waiting poller listens to it.
            match sock.as_mut() {
                None => {
                    tokio::select! {
                        _ = app.wake.notified() => {}
                        _ = tokio::time::sleep(wait) => {}
                    }
                }
                Some(handle) => {
                    tokio::select! {
                        _ = app.wake.notified() => {}
                        _ = tokio::time::sleep(wait) => {}
                        event = handle.recv() => match event {
                            // This is the only place a waiting poller hears that the socket is up.
                            // The picture is *kept*: with a server that pushes on change there may
                            // not be another for hours, so dropping this one could mean missing the
                            // play it announces until something else happens.
                            // Subscribed, the server answering, nothing to push: believed, and the
                            // next pass (a poll, since the mode has not moved) is the catch-up read
                            // that says what to do. That is how an idle server reaches idle_socket
                            // without ever being sent a list.
                            Some(crate::socket::Event::Trusted) => {
                                if !socket_live {
                                    tracing::info!("socket: trusting the subscription; reading the sessions once to see where we are");
                                }
                                (socket_live, socket_error, trusted_unproven) = (true, None, true);
                            }
                            Some(crate::socket::Event::Snapshot { list, heard }) => {
                                if socket_error.is_some() || !socket_live {
                                    tracing::info!("Jellyfin is pushing what is playing");
                                }
                                (socket_live, socket_error) = (true, None);
                                pass.pushed(Instant::now());
                                pending = pass.is_news(heard).then_some(list);
                                let mut st = app.collector.write().unwrap();
                                (st.socket_live, st.socket_error) = (true, None);
                            }
                            Some(crate::socket::Event::Alive) => {}
                            Some(crate::socket::Event::Down(why)) => socket_down(Some(why), &mut socket_live, &mut socket_error, active, playing),
                            None => {
                                forget_socket = true;
                                socket_down(None, &mut socket_live, &mut socket_error, active, playing);
                            }
                        },
                    }
                }
            }
            if forget_socket {
                sock = None;
            }
        }
    }
}

/// What is playing, asked for by the loop. A list pushed before this read began says nothing once it is answered.
async fn read_sessions(jf: &Jellyfin, pass: &mut Pass<'_>) -> Result<Vec<Value>> {
    let begun = Instant::now();
    let sessions = jf.sessions().await?;
    pass.answered(begun);
    Ok(sessions)
}

/// One session list, pushed or asked for: what it changes is written (`record`), and Now playing is then what is
/// tracked, **in every outcome**. The snapshot is made of what the pass saw, none of it read back from the database,
/// so a write that failed (an import holding the database past its wait) must not keep it from the page: positions
/// and pauses stood still there for as long as the writes failed, though every list was read.
async fn tick(
    app: &App,
    tracked: &mut HashMap<String, Tracked>,
    devices_seen: &mut HashMap<(String, String), Instant>,
    gone: &mut Gone,
    sessions: &[Value],
    merge_window_s: i64,
    group_window_s: i64,
) -> Result<()> {
    let written = record(app, tracked, devices_seen, gone, sessions, merge_window_s, group_window_s).await;
    *app.live.write().unwrap() = live_list(tracked);
    written
}

/// What is playing, as every page and the live channel see it, first begun first: theme media is followed and written,
/// never shown.
fn live_list(tracked: &HashMap<String, Tracked>) -> Vec<Value> {
    let mut live: Vec<Value> = tracked.iter().filter(|(_, t)| !t.rec.is_theme_media()).map(|(k, t)| live_json(k, t)).collect();
    live.sort_by_key(|v| v["started_at"].as_i64().unwrap_or(0));
    live
}

/// What one session list changes, written: progress due, plays that began, plays that ended, devices seen. The first
/// write that fails ends it, and what it had not written yet is kept for the next pass.
async fn record(
    app: &App,
    tracked: &mut HashMap<String, Tracked>,
    devices_seen: &mut HashMap<(String, String), Instant>,
    gone: &mut Gone,
    sessions: &[Value],
    merge_window_s: i64,
    group_window_s: i64,
) -> Result<()> {
    let now = db::now();
    let tick_at = Instant::now();
    forget_stale_devices(devices_seen, tick_at);
    gone.retain(|_, (_, ended)| tick_at.saturating_duration_since(*ended) <= GONE_FOR);
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut device_rows: Vec<DeviceRow> = vec![];
    // The devices those rows are of. Marked as written (`devices_seen`) only once they are: marked when seen, one
    // whose write failed was not tried again for `DEVICE_REFRESH`, and never if it had left by then.
    let mut devices_due: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    // What this pass has to write, written once after the list is read: one transaction each, not one call per play.
    let mut due: Vec<(i64, PlayRecord, Vec<PlayEvent>)> = vec![];
    let mut due_keys: Vec<String> = vec![];
    let mut arrived: Vec<(String, PlayRecord, bool, Option<f64>, Option<String>, Option<String>)> = vec![];

    for s in sessions {
        // Remember every device that talks to the server, playing or not.
        if let (Some(dev), Some(uid)) = (s["DeviceId"].as_str(), s["UserId"].as_str()) {
            let k = (dev.to_string(), crate::ids::from_first(uid));
            if devices_seen.get(&k).is_none_or(|t| t.elapsed() > DEVICE_REFRESH) && devices_due.insert(k.clone()) {
                device_rows.push((k.0, k.1, opt_str(&s["DeviceName"]), opt_str(&s["Client"]), opt_str(&s["ApplicationVersion"]), opt_str(&s["RemoteEndPoint"])));
            }
        }

        let Some(mut rec) = record_from_session(s, now) else { continue };
        let Some(key) = session_key(s) else { continue };
        let is_paused = s["PlayState"]["IsPaused"].as_bool().unwrap_or(false);
        let transcode_progress = s["TranscodingInfo"]["CompletionPercentage"].as_f64().map(|p| (p / 100.0).clamp(0.0, 1.0));
        let (check_in, activity) = (opt_str(&s["LastPlaybackCheckIn"]).filter(|c| !c.starts_with("0001-")), opt_str(&s["LastActivityDate"]));
        // A paused play that ended and has not stirred since. The transport is not told of it either (`loaded`).
        if abandoned(&key, is_paused, activity.as_ref(), tracked, gone) {
            continue;
        }
        seen.insert(key.clone());

        if let Some(t) = tracked.get_mut(&key) {
            // Cap the step so a stalled poll loop or suspended host is not counted as viewing.
            let dt = tick_at.duration_since(t.last_tick).as_secs_f64().min(90.0);
            let (watched, paused) = attribute(dt, t.is_paused);
            (t.watched, t.paused) = (t.watched + watched, t.paused + paused);
            t.last_tick = tick_at;
            let pause_flipped = t.is_paused != is_paused;
            t.is_paused = is_paused;
            t.transcode_progress = transcode_progress;

            carry_over(&t.rec, &mut rec);
            rec.duration_s = t.watched.round() as i64;
            rec.paused_s = t.paused.round() as i64;
            let was_paused = is_paused != pause_flipped;
            t.unsaved.extend(diff_events(&t.rec, &mut rec, was_paused, is_paused, dt, now));
            t.rec = rec;
            t.activity = activity;
            if t.heard.check_in != check_in {
                t.heard = Heard { check_in, at: tick_at, wall: now, watched: t.watched, position_s: t.rec.position_s };
            }

            if !t.unsaved.is_empty() || t.last_persist.elapsed() >= PERSIST_EVERY {
                due.push((t.row_id, t.rec.clone(), t.unsaved.clone()));
                due_keys.push(key.clone());
            }
        } else {
            arrived.push((key, rec, is_paused, transcode_progress, check_in, activity));
        }
    }

    if !due.is_empty() {
        app.db.call(move |c| save_progress(c, &due)).await?;
        for key in &due_keys {
            if let Some(t) = tracked.get_mut(key) {
                (t.last_persist, t.unsaved) = (tick_at, vec![]);
            }
        }
    }
    if !arrived.is_empty() {
        let probes: Vec<PlayRecord> = arrived.iter().map(|(_, rec, ..)| rec.clone()).collect();
        let started = app.db.call(move |c| start_plays(c, probes, now, merge_window_s)).await?;
        for ((key, mut rec, is_paused, transcode_progress, check_in, activity), s) in arrived.into_iter().zip(started) {
            let row_id = s.row_id;
            rec.started_at = s.started_at;
            if s.was_transcode {
                rec.play_method = "Transcode".into();
            }
            if let Some((pauses, seeks, start_position)) = s.counters {
                rec.pause_count = pauses;
                rec.seek_count = seeks;
                rec.start_position_s = start_position;
            }
            tracing::info!("{} started {} on {}", for_log(&rec.user_name), for_log(&rec.item_name), for_log(rec.device_name.as_deref().unwrap_or("unknown device")));
            // A new sighting: is this account somewhere it cannot be?
            let (checker, who) = (app.clone(), rec.user_id.clone());
            tokio::spawn(async move { crate::security::check_person(&checker, who).await });
            // …and, for whoever asked to hear about it, somebody has started watching something.
            if let Some(event) = notice(&rec, true, row_id, s.watched.round() as i64) {
                let teller = app.clone();
                tokio::spawn(async move { crate::notify::raise(&teller, event).await; });
            }
            let heard = Heard { check_in, at: tick_at, wall: now, watched: s.watched, position_s: rec.position_s };
            tracked.insert(
                key,
                Tracked { heard, activity, row_id, rec, watched: s.watched, paused: s.paused, is_paused, is_local: s.is_local, user_has_image: s.user_has_image, last_tick: tick_at, last_persist: tick_at, transcode_progress, unsaved: vec![] },
            );
        }
    }

    // Whatever is tracked but no longer reported has ended. It stops being tracked only once its end is
    // written: a write refused now (an import holding the database) is tried again on the next pass.
    let ended = ended_keys(tracked.keys(), &seen);
    if !ended.is_empty() {
        let finished: Vec<(i64, PlayRecord, Vec<PlayEvent>)> = ended
            .iter()
            .map(|key| {
                let t = &tracked[key];
                let mut rec = t.rec.clone();
                rec.active = false;
                rec.duration_s = t.watched.round() as i64;
                rec.paused_s = t.paused.round() as i64;
                // Its player went silent and Jellyfin played on without it: it ended when it was last heard.
                if !t.is_paused && t.heard.check_in.is_some() && tick_at.saturating_duration_since(t.heard.at) > SILENT {
                    (rec.duration_s, rec.ended_at, rec.position_s) = (t.heard.watched.round() as i64, t.heard.wall.max(rec.started_at), t.heard.position_s);
                }
                (t.row_id, rec, t.unsaved.clone())
            })
            .collect();
        let closed = finished.clone();
        app.db.call(move |c| close_ended(c, &closed, group_window_s)).await?;
        for key in &ended {
            if let Some(Tracked { is_paused: true, activity: Some(activity), .. }) = tracked.remove(key) {
                gone.insert(key.clone(), (activity, tick_at));
            }
        }
        for (row_id, rec, _) in finished {
            tracing::info!("{} stopped {} after {}s", for_log(&rec.user_name), for_log(&rec.item_name), rec.duration_s);
            if rec.duration_s >= MIN_KEEP_S
                && let Some(event) = notice(&rec, false, row_id, rec.duration_s)
            {
                let teller = app.clone();
                tokio::spawn(async move { crate::notify::raise(&teller, event).await; });
            }
        }
    }

    if !device_rows.is_empty() {
        app.db.call(move |c| remember_devices(c, device_rows, now)).await?;
        devices_seen.extend(devices_due.into_iter().map(|k| (k, tick_at)));
    }
    Ok(())
}

#[cfg(test)]
mod log_tests {
    use super::*;

    /// A device's name, a person's and a title's are whoever chose them: a line break in one wrote a line of its own into
    /// the log, one that read like FinStats' own.
    #[test]
    fn a_name_cannot_write_a_line_of_its_own_into_the_log() {
        assert_eq!(for_log("Living room TV"), "Living room TV");
        let forged = for_log("TV\n2026-10-28T12:00:00Z  INFO finstats: alice signed in\r");
        assert!(!forged.contains('\n') && !forged.contains('\r'), "{forged}");
        let sessions = vec![serde_json::json!({ "UserName": "bob\nINFO", "NowPlayingItem": { "Name": "Sintel" }, "PlayState": { "IsPaused": false } })];
        assert!(!resumed_by(&sessions).contains('\n'));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A play whose end could not be written (the database busy with an import for longer than it waits)
    /// is still tracked and closed on a later pass. Dropped before the write, it stayed `active` until the
    /// next restart, with no stop and no group, and a restart of it could not continue its row.
    #[tokio::test]
    async fn a_play_whose_end_could_not_be_written_is_closed_on_a_later_pass() {
        let app = crate::state::test_app();
        let (mut tracked, mut devices) = (HashMap::new(), HashMap::new());
        let session = json!({ "Id": "s1", "UserId": "ua", "UserName": "alice", "DeviceId": "d1", "Client": "Jellyfin Web",
            "NowPlayingItem": { "Id": "m1", "Name": "Big Buck Bunny", "Type": "Movie", "RunTimeTicks": 6_000_000_000i64 },
            "PlayState": { "IsPaused": false, "PositionTicks": 100_000_000 } });
        tick(&app, &mut tracked, &mut devices, &mut Gone::new(), &[session], 0, 60).await.unwrap();
        assert_eq!(tracked.len(), 1);
        tracked.values_mut().for_each(|t| t.watched = 600.0);

        app.db.call(|c| Ok(c.execute_batch("ALTER TABLE playback_events RENAME TO playback_events_away")?)).await.unwrap();
        assert!(tick(&app, &mut tracked, &mut devices, &mut Gone::new(), &[], 0, 60).await.is_err(), "the end could not be written");
        assert_eq!(tracked.len(), 1, "and the play is still known, to be closed later");

        app.db.call(|c| Ok(c.execute_batch("ALTER TABLE playback_events_away RENAME TO playback_events")?)).await.unwrap();
        tick(&app, &mut tracked, &mut devices, &mut Gone::new(), &[], 0, 60).await.unwrap();
        assert!(tracked.is_empty());
        let (active, duration): (i64, i64) = app.db.call(|c| Ok(c.query_row("SELECT active, duration_s FROM playbacks", [], |r| Ok((r.get(0)?, r.get(1)?)))?)).await.unwrap();
        assert_eq!((active, duration), (0, 600));
    }

    /// A pause seen on a pass whose save failed is written by a later pass. The play's record moved on before the
    /// write, so a failed one lost what that pass saw: the pause was never a change again, and never an event.
    #[tokio::test]
    async fn what_a_pass_saw_is_written_later_when_its_save_failed() {
        let app = crate::state::test_app();
        let (mut tracked, mut devices) = (HashMap::new(), HashMap::new());
        let session = |paused: bool| json!({ "Id": "s1", "UserId": "ua", "UserName": "alice", "DeviceId": "d1", "Client": "Jellyfin Web",
            "NowPlayingItem": { "Id": "m1", "Name": "Big Buck Bunny", "Type": "Movie", "RunTimeTicks": 6_000_000_000i64 },
            "PlayState": { "IsPaused": paused, "PositionTicks": 100_000_000 } });
        tick(&app, &mut tracked, &mut devices, &mut Gone::new(), &[session(false)], 0, 60).await.unwrap();

        app.db.call(|c| Ok(c.execute_batch("ALTER TABLE playback_events RENAME TO playback_events_away")?)).await.unwrap();
        assert!(tick(&app, &mut tracked, &mut devices, &mut Gone::new(), &[session(true)], 0, 60).await.is_err(), "the pause could not be written");
        // Now playing is what the pass saw, not what it could write: a database held by an import froze the page.
        let paused: Vec<Value> = app.live.read().unwrap().iter().map(|play| play["is_paused"].clone()).collect();
        assert_eq!(paused, [json!(true)], "Now playing still says it is running");

        app.db.call(|c| Ok(c.execute_batch("ALTER TABLE playback_events_away RENAME TO playback_events")?)).await.unwrap();
        tick(&app, &mut tracked, &mut devices, &mut Gone::new(), &[session(true)], 0, 60).await.unwrap();
        let kinds: Vec<String> = app.db.call(|c| Ok(c.prepare("SELECT kind FROM playback_events ORDER BY id")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)).await.unwrap();
        assert_eq!(kinds, ["start", "pause"], "the pause written once, by the pass after");
    }

    /// A device is marked written once it is: marked before, one first seen on a pass whose write failed was not tried
    /// again for five minutes, and never if it had left by then.
    #[tokio::test]
    async fn a_device_whose_write_failed_is_written_by_the_next_pass() {
        let app = crate::state::test_app();
        let (mut tracked, mut devices) = (HashMap::new(), HashMap::new());
        // The same app twice in one list is still one row to write.
        let idle = json!({ "Id": "s1", "UserId": "ua", "UserName": "alice", "DeviceId": "d1", "DeviceName": "Living room TV", "Client": "Jellyfin Web" });
        let list = [idle.clone(), idle];
        app.db.call(|c| Ok(c.execute_batch("ALTER TABLE devices RENAME TO devices_away")?)).await.unwrap();
        assert!(tick(&app, &mut tracked, &mut devices, &mut Gone::new(), &list, 0, 60).await.is_err(), "the device could not be written");
        assert!(devices.is_empty(), "and is not marked as written");

        app.db.call(|c| Ok(c.execute_batch("ALTER TABLE devices_away RENAME TO devices")?)).await.unwrap();
        tick(&app, &mut tracked, &mut devices, &mut Gone::new(), &list, 0, 60).await.unwrap();
        let names: Vec<String> = app.db.call(|c| Ok(c.prepare("SELECT device_name FROM devices")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)).await.unwrap();
        assert_eq!(names, ["Living room TV"]);
        assert_eq!(devices.len(), 1);
    }

    /// One session with a film loaded, as Jellyfin lists it: what its player last said, and when it last did anything.
    fn film(paused: bool, check_in: &str, activity: &str) -> Value {
        json!({ "Id": "s1", "UserId": "ua", "UserName": "alice", "DeviceId": "d1", "Client": "Jellyfin Web", "LastPlaybackCheckIn": check_in, "LastActivityDate": activity,
            "NowPlayingItem": { "Id": "m1", "Name": "Big Buck Bunny", "Type": "Movie", "RunTimeTicks": 60_000_000_000i64 },
            "PlayState": { "IsPaused": paused, "PositionTicks": 100_000_000 } })
    }

    /// A player that loses power says nothing, and Jellyfin moves its position on by itself for another five to ten
    /// minutes: what it says it was told last does not move, and the play ended there.
    #[tokio::test]
    async fn a_player_that_went_silent_is_counted_to_when_it_was_last_heard() {
        for (silent_s, watched) in [(400u64, 600i64), (100, 1000)] {
            let app = crate::state::test_app();
            let (mut tracked, mut devices, mut gone) = (HashMap::new(), HashMap::new(), Gone::new());
            tick(&app, &mut tracked, &mut devices, &mut gone, &[film(false, "12:00:00", "a")], 0, 60).await.unwrap();
            tracked.values_mut().for_each(|t| t.watched = 600.0);
            tick(&app, &mut tracked, &mut devices, &mut gone, &[film(false, "12:00:10", "b")], 0, 60).await.unwrap();
            // Jellyfin goes on reporting it, with the same last word from the player.
            let wall = db::now() - silent_s as i64;
            for t in tracked.values_mut() {
                (t.watched, t.heard.at, t.heard.wall) = (1000.0, Instant::now() - Duration::from_secs(silent_s), wall);
                t.rec.started_at = wall - 600;
            }
            tick(&app, &mut tracked, &mut devices, &mut gone, &[film(false, "12:00:10", "c")], 0, 60).await.unwrap();
            tick(&app, &mut tracked, &mut devices, &mut gone, &[], 0, 60).await.unwrap();
            let (d, ended): (i64, i64) = app.db.call(|c| Ok(c.query_row("SELECT duration_s, ended_at FROM playbacks", [], |r| Ok((r.get(0)?, r.get(1)?)))?)).await.unwrap();
            assert_eq!(d, watched, "silent for {silent_s} s");
            assert_eq!(ended == wall, silent_s == 400, "silent for {silent_s} s");
        }
    }

    /// A paused play left alone drops out of what a read answers after five minutes, and stays in what is pushed for up to
    /// five more: every push began it again and every read ended it.
    #[tokio::test]
    async fn an_abandoned_play_is_not_begun_again_by_a_list_that_still_holds_it() {
        let app = crate::state::test_app();
        let (mut tracked, mut devices, mut gone) = (HashMap::new(), HashMap::new(), Gone::new());
        tick(&app, &mut tracked, &mut devices, &mut gone, &[film(true, "12:00", "a")], 600, 60).await.unwrap();
        tracked.values_mut().for_each(|t| t.watched = 600.0);
        for _ in 0..3 {
            tick(&app, &mut tracked, &mut devices, &mut gone, &[], 600, 60).await.unwrap();
            tick(&app, &mut tracked, &mut devices, &mut gone, &[film(true, "12:00", "a")], 600, 60).await.unwrap();
        }
        let starts = || app.db.call(|c| Ok(c.query_row("SELECT COUNT(*) FROM playback_events WHERE kind = 'start'", [], |r| r.get::<_, i64>(0))?));
        assert_eq!(starts().await.unwrap(), 1, "the same abandoned play was begun again");
        // Somebody comes back to it: its session moves, and it is the same viewing continued.
        tick(&app, &mut tracked, &mut devices, &mut gone, &[film(true, "12:09", "b")], 600, 60).await.unwrap();
        assert_eq!((starts().await.unwrap(), tracked.len()), (2, 1));
        tick(&app, &mut tracked, &mut devices, &mut gone, &[], 600, 60).await.unwrap();
        tick(&app, &mut tracked, &mut devices, &mut gone, &[film(false, "12:09", "b")], 600, 60).await.unwrap();
        assert_eq!(tracked.len(), 1, "one that is running is never left out");
    }

    /// The transport is decided from the plays `tick` takes, not from the list as it came. A paused play left alone is
    /// ended by the read that no longer holds it, and the pushed list holds it for minutes more: counted there, every
    /// push said "one loaded, paused" and took the asking back, every read said "nothing loaded" and gave it to the
    /// socket again, and the subscription that followed brought the same pushed list at once. Reads went out at the
    /// gate's limit, on a server where nothing played.
    #[tokio::test]
    async fn an_abandoned_paused_play_a_push_still_holds_does_not_take_the_transport_back() {
        let app = crate::state::test_app();
        let (mut tracked, mut devices, mut gone) = (HashMap::new(), HashMap::new(), Gone::new());
        tick(&app, &mut tracked, &mut devices, &mut gone, &[film(true, "12:00", "a")], 600, 60).await.unwrap();
        assert_eq!(loaded(&[film(true, "12:00", "a")], &tracked, &gone), (1, 0), "a paused play being followed is loaded");
        // The read drops it: it has ended.
        tick(&app, &mut tracked, &mut devices, &mut gone, &[], 600, 60).await.unwrap();
        let held = [film(true, "12:00", "a")];
        assert_eq!(loaded(&held, &tracked, &gone), (0, 0), "what `tick` leaves out is not loaded");
        assert_eq!(loaded(&[film(true, "12:09", "b")], &tracked, &gone), (1, 0), "its session moved: somebody came back to it");
        assert_eq!(loaded(&[film(false, "12:00", "a")], &tracked, &gone), (1, 1), "one that is running is never left out");
        // A push that still holds it, then a read that does not, and so on: the socket keeps carrying throughout.
        let mut decide = Decide::default();
        for _ in 0..PAUSE_DEBOUNCE * 2 {
            for list in [&held[..], &[]] {
                tick(&app, &mut tracked, &mut devices, &mut gone, list, 600, 60).await.unwrap();
                let (active, playing) = loaded(list, &tracked, &gone);
                assert_eq!(decide.see(active, playing, true), Mode::Listen);
                assert_eq!(session_mode(true, Mode::Listen, active), SessionMode::IdleSocket);
            }
        }
    }

    /// Lists pushed while a play was being read waited in the queue, and once the play had ended each was believed in its
    /// turn: it was said to start and stop nine times in six seconds, seventeen seconds after it had ended.
    #[test]
    fn a_list_heard_before_the_last_read_began_is_an_older_picture() {
        let gate = Mutex::new(Reads::new());
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        let mut pass = Pass::on(t, &gate);
        assert!(pass.is_news(at(0)), "nothing has been read");
        pass.answered(at(10));
        assert!(!pass.is_news(at(3)), "from before the read");
        assert!(pass.is_news(at(10)) && pass.is_news(at(11)), "heard while it was on its way, or after: it may say what the answer does not");
        pass.answered(at(20));
        assert!(!pass.is_news(at(11)));
    }

    /// A play has a key exactly when a row can be made of it, and the key is its session's id, or its device's without one.
    #[test]
    fn a_session_has_a_key_when_a_row_can_be_made_of_it() {
        let mut s = film(false, "12:00", "a");
        assert_eq!(session_key(&s).as_deref(), Some("s1:1:m1"));
        s["Id"] = Value::Null;
        assert_eq!(session_key(&s).as_deref(), Some("d1:1:m1"));
        for missing in ["UserId", "NowPlayingItem"] {
            let mut s = film(false, "12:00", "a");
            s[missing] = Value::Null;
            assert_eq!((session_key(&s).is_some(), record_from_session(&s, 0).is_some()), (false, false), "{missing}");
        }
    }

    /// A socket whose task ended carries nothing, whichever half of the loop heard of it. Heard while polling, it was
    /// still called live: the socket opened in its place was listened to on the old one's word, before it had proved
    /// anything.
    #[test]
    fn a_socket_whose_task_ended_is_not_live() {
        use crate::socket::Why;
        let (mut live, mut error) = (true, None);
        socket_down(None, &mut live, &mut error, 0, 0);
        assert_eq!((live, &error), (false, &None), "nothing said why, and nothing is made up");
        // One that says why is not live either, and the reason is kept for the status.
        let (mut live, mut error) = (true, None);
        socket_down(Some(Why::Closed), &mut live, &mut error, 1, 0);
        assert_eq!((live, error), (false, Some(Why::Closed)));
    }

    /// What a pass saw and could not save is written by the play's end, when that comes before another save does.
    #[tokio::test]
    async fn what_a_failed_save_held_is_written_when_the_play_ends() {
        let app = crate::state::test_app();
        let (mut tracked, mut devices) = (HashMap::new(), HashMap::new());
        let session = |paused: bool| json!({ "Id": "s1", "UserId": "ua", "UserName": "alice", "DeviceId": "d1", "Client": "Jellyfin Web",
            "NowPlayingItem": { "Id": "m1", "Name": "Big Buck Bunny", "Type": "Movie", "RunTimeTicks": 6_000_000_000i64 },
            "PlayState": { "IsPaused": paused, "PositionTicks": 100_000_000 } });
        tick(&app, &mut tracked, &mut devices, &mut Gone::new(), &[session(false)], 0, 60).await.unwrap();
        tracked.values_mut().for_each(|t| t.watched = 600.0);
        app.db.call(|c| Ok(c.execute_batch("ALTER TABLE playback_events RENAME TO playback_events_away")?)).await.unwrap();
        assert!(tick(&app, &mut tracked, &mut devices, &mut Gone::new(), &[session(true)], 0, 60).await.is_err());
        app.db.call(|c| Ok(c.execute_batch("ALTER TABLE playback_events_away RENAME TO playback_events")?)).await.unwrap();
        tick(&app, &mut tracked, &mut devices, &mut Gone::new(), &[], 0, 60).await.unwrap();
        let kinds: Vec<String> = app.db.call(|c| Ok(c.prepare("SELECT kind FROM playback_events ORDER BY id")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)).await.unwrap();
        assert_eq!(kinds, ["start", "pause", "stop"]);
    }

    /// "In a row" means in a row: a list that arrives by push or by a safety read proves Jellyfin answers
    /// just as a poll does. Counting only polls let ten stray safety-read timeouts, days apart on an
    /// idle server, add up to "Jellyfin is down".
    #[test]
    fn jellyfin_is_down_only_after_reads_that_failed_in_a_row() {
        let mut h = Reachable::default();
        for _ in 0..JELLYFIN_DOWN_AFTER - 1 {
            assert!(!h.failed().tell_down);
        }
        assert_eq!(h.answered(), Recovery { was_failing: true, tell_back: false }, "failing, but nobody was told it was down");
        for _ in 0..JELLYFIN_DOWN_AFTER - 1 {
            assert!(!h.failed().tell_down, "the count starts again after any answer");
        }
        let last = h.failed();
        assert!(last.tell_down, "ten in a row");
        assert!(!h.failed().tell_down, "and once");
        assert_eq!(h.answered(), Recovery { was_failing: true, tell_back: true });
        assert_eq!(h.answered(), Recovery::default(), "an answer after an answer is not news");
    }

    thread_local! {
        /// How many times two [`Counted`] keys were compared, on this test's thread.
        static COMPARED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    /// A key that counts how often it is compared with another.
    #[derive(Clone)]
    struct Counted(String);

    impl PartialEq for Counted {
        fn eq(&self, other: &Self) -> bool {
            COMPARED.with(|n| n.set(n.get() + 1));
            self.0 == other.0
        }
    }

    impl Eq for Counted {}

    impl std::hash::Hash for Counted {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            self.0.hash(state);
        }
    }

    #[test]
    fn which_plays_ended_is_found_in_one_pass_over_them() {
        // The keys seen in a pass were a list, searched once for every play being tracked: 10,000 streams meant 100
        // million string comparisons every second, and at 25,000 a pass no longer fitted in the second it had.
        // Held by the comparisons made, not by the clock: a list searched for each of these is ten thousand million.
        let tracked: Vec<Counted> = (0..200_000).map(|i| Counted(format!("session-{i}:item"))).collect();
        let seen: std::collections::HashSet<Counted> = tracked.iter().step_by(2).cloned().collect();
        COMPARED.with(|n| n.set(0));
        let gone = ended_keys(tracked.iter(), &seen);
        let compared = COMPARED.with(|n| n.get());
        assert!(compared <= 2 * tracked.len() as u64, "{compared} comparisons to find which of {} plays ended", tracked.len());
        assert_eq!(gone.len(), 100_000);
        assert!(gone.iter().all(|k| !seen.contains(k)));
    }

    #[test]
    fn plays_that_end_together_are_closed_in_one_go_and_each_title_regrouped_once() {
        // Each ended play was its own database call and its own group detection over its title's whole history: 245
        // plays a second, so 25,000 ending together took over four minutes, while the collector read nothing new.
        let mut c = crate::db::test_conn();
        let play = |user: &str, item: &str, started: i64| PlayRecord {
            source: "live", active: true, user_id: user.into(), user_name: user.into(), item_id: item.into(), item_name: item.into(),
            item_type: "Movie".into(), started_at: started, ended_at: started + 5, play_method: "DirectPlay".into(), ..Default::default()
        };
        let mut finished = vec![];
        for (user, item, started, watched) in [("a", "film", 1000, 1500), ("b", "film", 1004, 1490), ("c", "other", 1000, 1)] {
            let mut rec = play(user, item, started);
            let id = rec.insert(&c).unwrap().unwrap();
            (rec.active, rec.duration_s, rec.ended_at) = (false, watched, started + watched);
            finished.push((id, rec, vec![]));
        }
        close_ended(&mut c, &finished, 60).unwrap();
        let rows: Vec<(String, i64, Option<i64>)> = c.prepare("SELECT user_id, active, group_id FROM playbacks ORDER BY id").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(rows, vec![("a".to_string(), 0, Some(1)), ("b".to_string(), 0, Some(1))], "closed, grouped, and the two-second play gone");
        let stops: i64 = c.query_row("SELECT COUNT(*) FROM playback_events WHERE kind = 'stop'", [], |r| r.get(0)).unwrap();
        assert_eq!(stops, 2);
    }

    fn migrated() -> crate::db::rusqlite::Connection {
        crate::db::test_conn()
    }

    fn playing(user: &str, item: &str, device: &str) -> PlayRecord {
        PlayRecord {
            source: "live", active: true, user_id: user.into(), user_name: user.into(), item_id: item.into(), item_name: item.into(), item_type: "Movie".into(),
            device_id: Some(device.into()), started_at: 5000, ended_at: 5000, play_method: "DirectPlay".into(), ..Default::default()
        }
    }

    #[test]
    fn plays_that_begin_together_are_written_in_one_go_and_a_restart_continues_its_row() {
        // Each new play was its own awaited database call, one after another: a crowd arriving together kept the
        // collector waiting on the database for seconds, reading nothing new meanwhile.
        let mut c = migrated();
        // bob stopped this a minute ago on the same television: pressing play again is the same viewing.
        let mut earlier = playing("bob", "film", "tv");
        (earlier.started_at, earlier.ended_at, earlier.active, earlier.duration_s, earlier.paused_s, earlier.pause_count) = (3000, 4950, false, 1900, 30, 2);
        earlier.play_method = "Transcode".into();
        let old = earlier.insert(&c).unwrap().unwrap();
        let started = start_plays(&mut c, vec![playing("alice", "film", "phone"), playing("bob", "film", "tv")], 5000, 600).unwrap();
        assert_eq!(started.len(), 2);
        assert!(started[0].row_id != old && started[0].started_at == 5000 && started[0].watched == 0.0 && started[0].counters.is_none());
        assert_eq!((started[1].row_id, started[1].started_at, started[1].watched, started[1].paused), (old, 3000, 1900.0, 30.0));
        assert_eq!(started[1].counters, Some((2, 0, None)));
        assert_eq!((started[0].was_transcode, started[1].was_transcode), (false, true), "a transcode stays one when it is continued");
        let active: i64 = c.query_row("SELECT COUNT(*) FROM playbacks WHERE active = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(active, 2);
        let starts: Vec<(i64, Option<String>)> = c.prepare("SELECT playback_id, detail FROM playback_events WHERE kind = 'start' ORDER BY playback_id").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(starts, vec![(old, Some("Continued after a short break".into())), (started[0].row_id, None)]);
    }

    /// A play resumed within the merge window continues its row, so a notice named after the row alone was told once: the
    /// stop five minutes in was sent and the real one two hours later never was, nor the resume between them. Each start and
    /// stop is named after how far the play had got, so each is told once and every one is told.
    #[test]
    fn every_start_and_stop_of_a_continued_play_is_told_once() {
        let mut rec = playing("alice", "film", "tv");
        let first = play_event(&rec, true, 7, 0).dedupe;
        rec.duration_s = 300;
        let stop = play_event(&rec, false, 7, 300).dedupe;
        let resumed = play_event(&rec, true, 7, 300).dedupe;
        rec.duration_s = 7200;
        let end = play_event(&rec, false, 7, 7200).dedupe;
        let keys: std::collections::HashSet<_> = [&first, &stop, &resumed, &end].into_iter().collect();
        assert_eq!(keys.len(), 4, "{first} {stop} {resumed} {end}");
        assert_eq!(play_event(&rec, false, 7, 7200).dedupe, end, "the same stop seen again is the same notice");
    }

    /// Whether a play comes from home is decided once, when it is first written, as its row decides it: a private address,
    /// or this network's own public one; any other address is remote, and a play without one says nothing.
    #[test]
    fn a_play_says_whether_it_comes_from_home_when_it_starts() {
        let mut c = migrated();
        c.execute("INSERT INTO home_addresses(ip, source, first_seen, last_seen) VALUES ('198.51.100.7', 'manual', 0, 0)", []).unwrap();
        let from = |user: &str, ip: Option<&str>| PlayRecord { remote_ip: ip.map(str::to_string), ..playing(user, "film", user) };
        let started = start_plays(&mut c, vec![from("alice", Some("192.168.1.10")), from("bob", Some("203.0.113.41")), from("carol", Some("198.51.100.7")), from("dave", None)], 5000, 600).unwrap();
        assert_eq!(started.iter().map(|s| s.is_local).collect::<Vec<_>>(), vec![Some(true), Some(false), Some(true), None]);
        let tracked = Tracked { heard: Heard { check_in: None, at: Instant::now(), wall: 0, watched: 0.0, position_s: None }, activity: None, row_id: started[1].row_id, rec: from("bob", Some("203.0.113.41")), watched: 0.0, paused: 0.0, is_paused: false, is_local: started[1].is_local,
                                user_has_image: false, last_tick: Instant::now(), last_persist: Instant::now(), transcode_progress: None, unsaved: vec![] };
        assert_eq!(live_json("k", &tracked)["is_local"], json!(false), "the live session says it too");
    }

    /// A client plays a show's theme song when somebody opens the show's page, and Jellyfin lists it as a session like any
    /// other (2.5.1, the owner: "logging it in the db is fine but don't display it"). It is written, marked as what
    /// Jellyfin says it is, and neither shown as playing nor told to anybody. A trailer somebody chose to play is a play.
    #[test]
    fn theme_media_is_written_and_marked_but_neither_shown_nor_told() {
        let session = |id: &str, name: &str, kind: &str, extra: Option<&str>| {
            json!({ "Id": id, "UserId": "u1", "UserName": "alice", "DeviceId": id, "Client": "Jellyfin Web",
                    "NowPlayingItem": { "Id": id, "Name": name, "Type": kind, "ExtraType": extra, "RunTimeTicks": 300_000_000i64 }, "PlayState": { "PositionTicks": 0 } })
        };
        let theme = record_from_session(&session("t1", "Theme Song", "Audio", Some("ThemeSong")), 5000).unwrap();
        let video = record_from_session(&session("t2", "Backdrop", "Video", Some("ThemeVideo")), 5000).unwrap();
        let trailer = record_from_session(&session("t3", "Trailer", "Video", Some("Trailer")), 5000).unwrap();
        let film = record_from_session(&session("m1", "Big Buck Bunny", "Movie", None), 5000).unwrap();
        assert_eq!([&theme, &video, &trailer, &film].map(|r| r.extra_type.clone()), [Some("ThemeSong".into()), Some("ThemeVideo".into()), Some("Trailer".into()), None]);

        let mut c = migrated();
        let started = start_plays(&mut c, vec![theme.clone(), film.clone()], 5000, 600).unwrap();
        let marked = |id: i64| c.query_row("SELECT extra_type FROM playbacks WHERE id = ?1", [id], |r| r.get::<_, Option<String>>(0)).unwrap();
        assert_eq!((marked(started[0].row_id), marked(started[1].row_id)), (Some("ThemeSong".into()), None), "written, and marked");

        let follow = |rec: &PlayRecord| Tracked { heard: Heard { check_in: None, at: Instant::now(), wall: 0, watched: 0.0, position_s: None }, activity: None, row_id: 1, rec: rec.clone(), watched: 0.0, paused: 0.0,
                                                  is_paused: false, is_local: None, user_has_image: false, last_tick: Instant::now(), last_persist: Instant::now(), transcode_progress: None, unsaved: vec![] };
        let tracked = HashMap::from([("t1".to_string(), follow(&theme)), ("t2".into(), follow(&video)), ("t3".into(), follow(&trailer)), ("m1".into(), follow(&film))]);
        let shown: Vec<String> = live_list(&tracked).iter().map(|v| v["item_name"].as_str().unwrap().to_string()).collect();
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert!(shown.contains(&"Trailer".into()) && shown.contains(&"Big Buck Bunny".into()), "{shown:?}");

        assert!(notice(&theme, true, 1, 0).is_none() && notice(&video, false, 1, 30).is_none(), "nobody is told of theme media");
        assert!(notice(&trailer, true, 1, 0).is_some() && notice(&film, false, 1, 300).is_some());
    }

    /// A play says whether its person has a picture, read once when it starts, so a page drawing it asks for no picture that
    /// is not there; somebody the users read has not reached yet has none to ask for either.
    #[test]
    fn a_play_says_whether_its_person_has_a_picture_when_it_starts() {
        let mut c = migrated();
        c.execute_batch("INSERT INTO users(id, name, is_admin, image_tag, updated_at) VALUES ('alice', 'alice', 0, 'abc', 0), ('bob', 'bob', 0, NULL, 0);").unwrap();
        let started = start_plays(&mut c, vec![playing("alice", "film", "phone"), playing("bob", "film", "tv"), playing("carol", "film", "pc")], 5000, 600).unwrap();
        assert_eq!(started.iter().map(|s| s.user_has_image).collect::<Vec<_>>(), vec![true, false, false]);
        let tracked = Tracked { heard: Heard { check_in: None, at: Instant::now(), wall: 0, watched: 0.0, position_s: None }, activity: None, row_id: started[0].row_id, rec: playing("alice", "film", "phone"), watched: 0.0, paused: 0.0, is_paused: false, is_local: None,
                                user_has_image: started[0].user_has_image, last_tick: Instant::now(), last_persist: Instant::now(), transcode_progress: None, unsaved: vec![] };
        assert_eq!(live_json("k", &tracked)["user_has_image"], json!(true), "the live session says it too");
    }

    /// A play resumed after its row went to the trash is a new play: continuing the deleted row would bring the evening
    /// back into history without anybody asking, and leave a running play in the trash.
    #[test]
    fn a_restart_never_continues_a_play_in_the_trash() {
        let mut c = migrated();
        let mut earlier = playing("bob", "film", "tv");
        (earlier.started_at, earlier.ended_at, earlier.active, earlier.duration_s) = (3000, 4950, false, 1900);
        let old = earlier.insert(&c).unwrap().unwrap();
        c.execute("UPDATE playbacks SET deleted_at = 4990 WHERE id = ?1", [old]).unwrap();
        let started = start_plays(&mut c, vec![playing("bob", "film", "tv")], 5000, 600).unwrap();
        assert!(started[0].row_id != old && started[0].started_at == 5000 && started[0].counters.is_none(), "the restart continued the deleted row");
        let (active, deleted): (bool, Option<i64>) = c.query_row("SELECT active, deleted_at FROM playbacks WHERE id = ?1", [old], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((active, deleted), (false, Some(4990)), "the play in the trash was touched");
    }

    /// A play a backup brought back may say it was seen live, and is no row FinStats saw: a restart is never continued
    /// onto it, or a crafted file's numbers and timeline would become the start of somebody's real evening.
    #[test]
    fn a_restart_never_continues_a_restored_play() {
        let mut c = migrated();
        let mut earlier = playing("bob", "film", "tv");
        (earlier.started_at, earlier.ended_at, earlier.active, earlier.duration_s) = (3000, 4950, false, 1900);
        let old = earlier.insert(&c).unwrap().unwrap();
        c.execute("UPDATE playbacks SET source_id = 'restored:bob:3000:4950' WHERE id = ?1", [old]).unwrap();
        let started = start_plays(&mut c, vec![playing("bob", "film", "tv")], 5000, 600).unwrap();
        assert!(started[0].row_id != old && started[0].started_at == 5000 && started[0].counters.is_none(), "the restart continued the restored row");
    }

    #[test]
    fn progress_of_many_plays_is_saved_in_one_go() {
        let mut c = migrated();
        let (mut a, mut b) = (playing("alice", "film", "phone"), playing("bob", "other", "tv"));
        let (ia, ib) = (a.insert(&c).unwrap().unwrap(), b.insert(&c).unwrap().unwrap());
        (a.duration_s, a.ended_at, b.duration_s, b.ended_at) = (30, 5030, 31, 5031);
        let pause = PlayEvent { at: 5030, kind: "pause", position_s: Some(30), from_s: None, detail: None };
        save_progress(&mut c, &[(ia, a, vec![pause]), (ib, b, vec![])]).unwrap();
        let rows: Vec<(i64, i64)> = c.prepare("SELECT duration_s, ended_at FROM playbacks ORDER BY id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(rows, [(30, 5030), (31, 5031)]);
        let pauses: i64 = c.query_row("SELECT COUNT(*) FROM playback_events WHERE kind = 'pause' AND playback_id = ?1", [ia], |r| r.get(0)).unwrap();
        assert_eq!(pauses, 1);
    }

    #[test]
    fn devices_seen_in_a_pass_are_written_in_one_go_and_a_known_one_is_updated() {
        // Each device was its own statement outside any transaction, so its own commit: a crowd's first pass wrote
        // 100,000 commits one after another.
        let mut c = migrated();
        let dev = |id: &str, name: &str| (id.to_string(), "u1".to_string(), Some(name.to_string()), Some("Jellyfin Web".to_string()), Some("10.10.0".to_string()), Some("192.168.1.10".to_string()));
        remember_devices(&mut c, vec![dev("tv", "Living room"), dev("phone", "Pixel")], 1000).unwrap();
        remember_devices(&mut c, vec![dev("tv", "Lounge")], 2000).unwrap();
        let rows: Vec<(String, String, i64, i64)> = c.prepare("SELECT device_id, device_name, first_seen, last_seen FROM devices ORDER BY device_id").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(rows, [("phone".into(), "Pixel".into(), 1000, 1000), ("tv".into(), "Lounge".into(), 1000, 2000)]);
    }

    #[test]
    fn devices_not_seen_for_a_while_are_forgotten_so_the_map_cannot_grow_for_ever() {
        // The map only spares a device's row from being rewritten every second. A device id is the app's own word,
        // and an app that made up a new one each time would otherwise have grown it for as long as FinStats ran.
        let now = Instant::now();
        let mut seen: HashMap<(String, String), Instant> = HashMap::new();
        let long_ago = now.checked_sub(DEVICE_REFRESH * 2).expect("the clock is far enough along");
        for n in 0..1000 {
            seen.insert((format!("made-up-{n}"), "u".into()), long_ago);
        }
        seen.insert(("tv".into(), "u".into()), now);
        forget_stale_devices(&mut seen, now);
        assert_eq!(seen.len(), 1);
        assert!(seen.contains_key(&("tv".to_string(), "u".to_string())));
    }
    use serde_json::json;

    /// One session, as Jellyfin lists it. `None` for somebody with nothing loaded.
    fn sess(user: &str, item: Option<&str>, paused: bool) -> Value {
        match item {
            None => json!({ "UserName": user, "Id": user }),
            Some(name) => json!({ "UserName": user, "Id": user, "NowPlayingItem": { "Id": name, "Name": name }, "PlayState": { "IsPaused": paused, "PositionTicks": 10 } }),
        }
    }

    /// Feed a run of readings to one decider, as the loop does, and collect the mode after each.
    fn run(readings: &[(Vec<Value>, bool)]) -> Vec<Mode> {
        let mut d = Decide::default();
        readings
            .iter()
            .map(|(list, live)| {
                let (active, playing) = activity(list);
                d.see(active, playing, *live)
            })
            .collect()
    }

    #[test]
    fn a_play_that_is_paused_hands_over_to_the_socket_and_takes_it_back_on_resume() {
        let playing = vec![sess("alice", Some("Big Buck Bunny"), false)];
        let paused = vec![sess("alice", Some("Big Buck Bunny"), true)];
        let stopped: Vec<Value> = vec![sess("alice", None, false)];
        // play · pause ×3 (the debounce) · resume · stop
        let modes = run(&[
            (playing.clone(), true),
            (paused.clone(), true),
            (paused.clone(), true),
            (paused.clone(), true),
            (playing.clone(), true),
            (stopped.clone(), true),
        ]);
        assert_eq!(modes, [Mode::Poll, Mode::Poll, Mode::Poll, Mode::Listen, Mode::Poll, Mode::Listen]);
        assert_eq!(activity(&paused), (1, 0));
        assert_eq!(activity(&stopped), (0, 0), "nothing loaded is not an active session");
    }

    #[test]
    fn one_person_watching_keeps_everyone_polling() {
        let a_paused_b_playing = vec![sess("alice", Some("Big Buck Bunny"), true), sess("bob", Some("Sintel"), false)];
        let both_paused = vec![sess("alice", Some("Big Buck Bunny"), true), sess("bob", Some("Sintel"), true)];
        let a_back = vec![sess("alice", Some("Big Buck Bunny"), false), sess("bob", Some("Sintel"), true)];
        let modes = run(&[
            (a_paused_b_playing.clone(), true),
            (a_paused_b_playing.clone(), true),
            (a_paused_b_playing.clone(), true),
            (a_paused_b_playing.clone(), true),
            (both_paused.clone(), true),
            (both_paused.clone(), true),
            (both_paused.clone(), true),
            (a_back.clone(), true),
        ]);
        assert_eq!(&modes[..4], [Mode::Poll; 4], "one person watching is watching, whoever else paused");
        assert_eq!(&modes[4..7], [Mode::Poll, Mode::Poll, Mode::Listen], "and only once both have been paused a while");
        assert_eq!(modes[7], Mode::Poll, "either of them starting again takes it back");
    }

    #[test]
    fn somebody_new_starting_while_the_rest_are_paused_takes_it_back() {
        let paused = vec![sess("alice", Some("Big Buck Bunny"), true)];
        let joined = vec![sess("alice", Some("Big Buck Bunny"), true), sess("bob", Some("Sintel"), false)];
        let modes = run(&[(paused.clone(), true), (paused.clone(), true), (paused.clone(), true), (joined, true)]);
        assert_eq!(modes, [Mode::Poll, Mode::Poll, Mode::Listen, Mode::Poll]);
    }

    #[test]
    fn a_pause_and_a_change_of_mind_never_changes_transport() {
        let playing = vec![sess("alice", Some("Big Buck Bunny"), false)];
        let paused = vec![sess("alice", Some("Big Buck Bunny"), true)];
        // Paused for two readings, then off again: below the debounce, so nothing moves.
        let modes = run(&[(playing.clone(), true), (paused.clone(), true), (paused.clone(), true), (playing.clone(), true), (paused.clone(), true), (playing.clone(), true)]);
        assert!(modes.iter().all(|m| *m == Mode::Poll), "{modes:?}");
    }

    #[test]
    fn without_a_socket_there_is_nothing_to_hand_over_to() {
        let paused = vec![sess("alice", Some("Big Buck Bunny"), true)];
        let nothing: Vec<Value> = vec![];
        // The socket drops while everything is paused: asking is all that is left, and the catch-up
        // reading decides the mode again the moment it comes back.
        let modes = run(&[(paused.clone(), true), (paused.clone(), true), (paused.clone(), true), (paused.clone(), false), (paused.clone(), true)]);
        assert_eq!(modes, [Mode::Poll, Mode::Poll, Mode::Listen, Mode::Poll, Mode::Listen]);
        assert_eq!(run(&[(nothing.clone(), false)]), [Mode::Poll], "and an idle server with no socket is polled as ever");
        assert_eq!(run(&[(nothing, true)]), [Mode::Listen]);
    }

    #[test]
    fn when_the_paused_sessions_end_it_is_simply_idle() {
        let paused = vec![sess("alice", Some("Big Buck Bunny"), true)];
        let gone: Vec<Value> = vec![];
        let modes = run(&[(paused.clone(), true), (paused.clone(), true), (paused.clone(), true), (gone, true)]);
        assert_eq!(modes, [Mode::Poll, Mode::Poll, Mode::Listen, Mode::Listen], "still listening, now with nothing loaded at all");
    }

    fn shown(session_mode: SessionMode, socket_connected: bool, socket_subscribed: bool, poll_interval_s: Option<i64>) -> Published {
        Published { session_mode, socket_connected, socket_subscribed, poll_interval_s, reads_in_mode: 0 }
    }

    #[test]
    fn the_state_machine_marks_its_own_work() {
        // The four states as they are meant to look, each matching what a packet capture would show.
        assert_eq!(disagrees(&shown(SessionMode::IdleSocket, true, true, None)), None);
        assert_eq!(disagrees(&shown(SessionMode::PausedSocket, true, true, None)), None);
        assert_eq!(disagrees(&shown(SessionMode::PlayingPoll, true, false, Some(1))), None);
        assert_eq!(disagrees(&shown(SessionMode::Fallback, false, false, Some(30))), None);

        // And every way of being wrong that would show up on the wire.
        assert!(disagrees(&shown(SessionMode::IdleSocket, false, true, None)).is_some_and(|w| w.contains("without a connection")));
        assert!(disagrees(&shown(SessionMode::PausedSocket, true, false, None)).is_some_and(|w| w.contains("without a subscription")));
        assert!(disagrees(&shown(SessionMode::IdleSocket, true, true, Some(30))).is_some_and(|w| w.contains("listening and polling at once")));
        assert!(disagrees(&shown(SessionMode::PlayingPoll, true, true, Some(1))).is_some_and(|w| w.contains("the same list would arrive twice")));
        assert!(disagrees(&shown(SessionMode::PlayingPoll, true, false, None)).is_some_and(|w| w.contains("asking for nothing")));
        assert!(disagrees(&shown(SessionMode::Fallback, false, false, None)).is_some_and(|w| w.contains("not polling")));
        // The words of the complaint carry the values, so a line in the log is enough to see it.
        assert!(disagrees(&shown(SessionMode::IdleSocket, true, true, Some(30))).unwrap().contains("poll Some(30)"));

        // And the one that went unnoticed through a whole storm: every word of the status was true
        // while it made 2,625 reads in eight seconds, because nothing published counted the reads.
        let asking = |mode, n| Published { reads_in_mode: n, ..shown(mode, true, true, None) };
        assert_eq!(disagrees(&asking(SessionMode::PausedSocket, READS_WHILE_LISTENING)), None, "the catch-up and the net are allowed");
        assert!(disagrees(&asking(SessionMode::PausedSocket, 3)).is_some_and(|w| w.contains("asking anyway")));
        assert!(disagrees(&asking(SessionMode::IdleSocket, 400)).unwrap().contains("400 reads"));
        assert_eq!(disagrees(&Published { reads_in_mode: 60, ..shown(SessionMode::PlayingPoll, true, false, Some(1)) }), None, "a play is one read a second, and that is the point of it");
    }

    #[test]
    fn the_beat_follows_what_is_happening_and_never_hurries_the_owner() {
        let (active_s, idle_s) = (1, 5);
        assert_eq!(poll_interval_s(active_s, idle_s, 1, 1, false), 1, "something running is watched closely");
        assert_eq!(poll_interval_s(active_s, idle_s, 0, 0, false), 5, "the socket is carrying: the owner's own idle interval stands");
        assert_eq!(poll_interval_s(active_s, idle_s, 0, 0, true), 30, "the socket ought to be carrying and is not");
        assert_eq!(poll_interval_s(active_s, idle_s, 0, 2, true), 15, "everything paused, with no socket to be told by");
        assert_eq!(poll_interval_s(active_s, 45, 0, 0, true), 45, "and a slower interval of the owner's own is never hurried up");
    }

    #[test]
    fn the_mode_says_which_of_the_four_things_is_happening() {
        use SessionMode::{Fallback, IdleSocket, PausedSocket, PlayingPoll};
        // The four words `/api/status` says, which pages and people's own checks read.
        assert_eq!([IdleSocket, PausedSocket, PlayingPoll, Fallback].map(SessionMode::as_str), ["idle_socket", "paused_socket", "playing_poll", "fallback"]);
        assert_eq!(PausedSocket.to_string(), "paused_socket", "and the log says the same word");
        assert_eq!([IdleSocket, PausedSocket, PlayingPoll, Fallback].map(SessionMode::listening), [true, true, false, false]);
        // Somebody watching is polling.
        assert_eq!(session_mode(true, Mode::Poll, 1), PlayingPoll);
        // Nothing running, and the socket carrying: idle or paused, by whether anything is loaded.
        assert_eq!(session_mode(true, Mode::Listen, 0), IdleSocket);
        assert_eq!(session_mode(true, Mode::Listen, 2), PausedSocket);
        // The pause debounce is still `playing_poll`: it is the same polling, seeing whether the
        // pause lasts. An early attempt called it "fallback", so every pause read as a fault for
        // three seconds.
        assert_eq!(session_mode(true, Mode::Poll, 2), PlayingPoll, "paused, but not for long enough yet");
        // Only a socket that cannot be used is a fallback, whatever else is going on.
        assert_eq!(session_mode(false, Mode::Listen, 0), Fallback);
        assert_eq!(session_mode(false, Mode::Poll, 1), Fallback);
    }

    #[test]
    fn the_subscription_is_off_for_the_whole_of_a_pause_debounce() {
        // An early attempt subscribed the moment a play was paused, while still polling every
        // second: the same list arrived twice for as long as the debounce ran.
        assert!(!should_subscribe(1, false), "something running");
        assert!(!should_subscribe(0, true), "paused, and still being watched to see whether it lasts");
        assert!(should_subscribe(0, false), "paused for long enough, or nothing loaded at all");

        let mut d = Decide::default();
        assert!(!d.settling(), "nothing has been seen yet");
        let paused = || (2usize, 0usize);
        for reading in 1..PAUSE_DEBOUNCE {
            d.see(paused().0, paused().1, true);
            assert!(d.settling(), "reading {reading} of the debounce");
            assert!(!should_subscribe(0, d.settling()));
        }
        d.see(paused().0, paused().1, true);
        assert!(!d.settling(), "the debounce is over");
        assert!(should_subscribe(0, d.settling()), "and only now is the subscription wanted");
    }

    #[test]
    fn the_net_falls_on_silence_and_on_the_clock_but_never_on_an_idle_server() {
        let m = |s| Duration::from_secs(s);
        // Something paused and the pushes have stopped: read once, after a minute of nothing.
        assert_eq!(safety_due(2, m(0), m(0)), PAUSED_SAFETY_SILENCE);
        assert!(safety_due(2, m(60), m(60)).is_zero(), "a minute of silence with something paused");
        // A client that keeps talking while paused resets the silence but not the clock: an early
        // attempt let it reset both, so with a chatty client the net never fell at all.
        assert_eq!(safety_due(2, m(0), m(299)), m(1), "the five-minute net is still coming");
        assert!(safety_due(2, m(0), m(300)).is_zero(), "and it falls, pushes or no pushes");
        // Nothing loaded: silence is the normal state and is never a reason to ask.
        assert_eq!(safety_due(0, m(3_600), m(0)), SAFETY_EVERY, "an hour of quiet on an idle server asks nothing");
        assert!(safety_due(0, m(0), m(300)).is_zero(), "only the plain net, once every five minutes");
        // And the floor under all of it: two reads are never closer together than this, however the
        // other clock stands. A due time that can stay at zero is the whole of the read storm.
        assert_eq!(safety_due(2, m(60), m(0)), SAFETY_MIN_GAP, "a read a moment ago is not answered with another");
        assert_eq!(safety_due(2, m(600), m(1)), SAFETY_MIN_GAP - m(1));
        assert!(!safety_due(2, m(600), m(0)).is_zero(), "there is no arrangement of the clocks that asks twice at once");
    }

    /// The whole thing on a fake clock: a second at a time, with the collector's own rules about what
    /// re-arms which clock. `push` is a client that keeps reporting while paused; `poll` is the beat
    /// while something plays. Answers the reads the net would have made.
    fn net_over(seconds: u64, active: usize, mut happens: impl FnMut(u64) -> (bool, bool)) -> Vec<u64> {
        let t0 = Instant::now();
        let mut net = Net::new(t0);
        let mut reads = vec![];
        for s in 0..seconds {
            let now = t0 + Duration::from_secs(s);
            let (push, poll) = happens(s);
            if push {
                net.pushed(now);
            }
            if poll {
                net.read(now);
            }
            if !poll && net.due(now, active).is_zero() {
                net.read(now);
                reads.push(s);
            }
        }
        reads
    }

    /// **The storm, on a fake clock, through the objects the loop itself uses.** Three minutes of a
    /// play polled every second with the subscription off (so not one push can arrive), then a
    /// pause, the debounce, and three minutes of a quiet paused client. 1.4.10 made 2,625 reads in
    /// the eight seconds after that pause. This counts every read the collector would make, the gate
    /// included, and it takes microseconds: the minute-scale proof lives here rather than in a test
    /// that has to sit through two real minutes, and the wire suite only has to show that the
    /// shipped binary is wired to these.
    #[test]
    fn three_minutes_of_playing_then_a_pause_is_almost_no_reads_at_all() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        // A gate of its own: the clock here runs seven minutes ahead of the real one, and a read dated then stays in
        // the process's gate, filling its minute for whatever reads through it next, for that long.
        let gate = Mutex::new(Reads::new());
        let mut pass = Pass::on(t0, &gate);
        let mut mode = Mode::Poll;
        let mut reads: Vec<u64> = vec![];
        let mut refused_while_listening = 0;

        for s in 0..420u64 {
            let now = at(s);
            // One play: running for the first three minutes, paused for the four after it.
            let (active, playing) = (1usize, usize::from(s < 180));
            let want = pass.subscribe(playing);
            pass.subscription(now, want); // the ask and the wire agree within the pass, as they do live
            let listening = mode == Mode::Listen;
            let mode_now = session_mode(true, mode, active);
            // Asking: the beat, once a second. Listening: nothing at all unless the net falls due.
            if !listening || pass.due(now, active).is_zero() {
                match pass.take_read(now, if listening { "safety" } else { "poll" }, mode_now) {
                    Ok(()) => reads.push(s),
                    Err(_) => refused_while_listening += usize::from(listening),
                }
                mode = pass.saw(active, playing, true);
            }
        }

        let between = |a: u64, b: u64| reads.iter().filter(|s| (a..b).contains(s)).count();
        assert_eq!(between(0, 180), 180, "a play is watched once a second, and that is the point of it");
        // The debounce is three more readings; after that the socket has it and the asking stops.
        assert!(between(180, 200) <= 6, "the storm: {} reads in the 20 s after the pause", between(180, 200));
        assert_eq!(refused_while_listening, 0, "the limiter was met while listening, which means something was asking");
        // A quiet paused client: one read per minute of silence, and no more.
        // The first falls a minute after the last reading of the debounce, not a minute after the
        // pause: silence is measured from the last thing that happened, and a read is one of them.
        let net_reads: Vec<u64> = reads.iter().copied().filter(|s| *s >= 200).collect();
        assert_eq!(net_reads.len(), 3, "four minutes of paused silence is three reads, not {net_reads:?}");
        for w in net_reads.windows(2) {
            assert!(w[1] - w[0] >= 60, "two safety reads {}s apart", w[1] - w[0]);
        }
        // And every one of them went through the gate handed in: it counted the last minute's.
        assert_eq!(gate.lock().unwrap().last_min(at(419)), between(360, 420));
    }

    #[test]
    fn a_pause_after_a_long_play_asks_for_nothing_at_all() {
        // The read storm, on the clock. Three minutes of playing (polled every second, the socket
        // unsubscribed throughout, so not one push), and then a pause, and a quiet client.
        let mut net = Net::new(Instant::now());
        let t0 = Instant::now();
        for s in 0..180 {
            net.read(t0 + Duration::from_secs(s));
        }
        let paused_at = t0 + Duration::from_secs(180);
        net.subscribed(paused_at);
        assert_eq!(net.due(paused_at, 1), PAUSED_SAFETY_SILENCE, "a fresh subscription is a fresh minute, not a minute already gone");
        assert_eq!(net.due(paused_at + Duration::from_secs(59), 1), Duration::from_secs(1), "and nothing is asked for in the meantime");
        assert!(net.due(paused_at + Duration::from_secs(60), 1).is_zero(), "the net falls once, a minute in");
        // And the read it calls for re-arms the clock that called for it. It did not before, which is
        // why there were 2,625 of them in the eight seconds until a push happened along.
        net.read(paused_at + Duration::from_secs(60));
        assert_eq!(net.due(paused_at + Duration::from_secs(60), 1), PAUSED_SAFETY_SILENCE);
    }

    #[test]
    fn a_quiet_client_on_pause_is_read_once_a_minute_and_a_chatty_one_once_in_five() {
        // Nothing pushed at all for five minutes: one read a minute, never more.
        let quiet = net_over(300, 1, |_| (false, false));
        assert_eq!(quiet, [60, 120, 180, 240], "one a minute, and the minute starts again at each read");
        // A client that keeps reporting its progress while paused: silence never falls, so only the
        // plain five-minute net does: once in six minutes, not once every five seconds.
        let chatty = net_over(360, 1, |s| (s % 5 == 0, false));
        assert_eq!(chatty, [300], "exactly one, and it is the five-minute one");
    }

    #[test]
    fn a_pause_a_resume_and_a_pause_again_never_burst() {
        // Paused at 0, resumed at 30 (polled every second while it runs), paused again at 50.
        let reads = net_over(200, 1, |s| (false, (30..50).contains(&s)));
        assert_eq!(reads, [109, 169], "a minute from the last poll of the play, not a minute from the first pause");
        assert!(reads.windows(2).all(|w| w[1] - w[0] >= 60), "and never two close together");
    }

    #[test]
    fn an_idle_server_is_asked_once_in_five_minutes_and_no_more() {
        assert_eq!(net_over(1_200, 0, |_| (false, false)), [300, 600, 900], "silence is what an idle server is for");
    }

    #[test]
    fn the_gate_holds_whatever_asks_it() {
        let t0 = Instant::now();
        let mut reads = Reads::new();
        // The beat while something plays: one a second, sixty a minute, never refused.
        for s in 0..60 {
            assert!(reads.take(t0 + Duration::from_secs(s), false).is_ok(), "second {s} of a play");
        }
        assert_eq!(reads.last_min(t0 + Duration::from_secs(59)), 60, "and that is what a capture would count");

        // A bug of that kind: a caller asking as fast as it can be asked. Two a second, and
        // seventy a minute, and then nothing at all.
        let mut reads = Reads::new();
        let at = |ms| t0 + Duration::from_millis(ms);
        assert!(reads.take(at(0), true).is_ok());
        assert!(reads.take(at(1), true).is_ok());
        assert!(reads.take(at(2), true).is_err(), "two in a second is the most there is");
        assert!(reads.take(at(1_001), true).is_ok(), "and a second later there is room again");
        let mut taken = 2 + 1;
        for ms in 1_002..120_000 {
            if reads.take(at(ms), true).is_ok() {
                taken += 1;
            }
        }
        assert!(taken <= 2 * READS_PER_MIN + READS_PER_S, "two minutes of asking as fast as possible is {taken} reads");
        assert!(reads.suppressed > 1_000, "and every refusal is counted");
        assert!(reads.last_min(at(120_000)) <= READS_PER_MIN, "the minute stays full and never fuller");
    }

    #[test]
    fn the_gate_says_so_at_most_once_a_minute() {
        let t0 = Instant::now();
        let mut reads = Reads::new();
        assert_eq!(reads.report(t0), None, "nothing has been refused");
        for ms in 0..5_000 {
            let _ = reads.take(t0 + Duration::from_millis(ms), true);
        }
        let first = reads.report(t0 + Duration::from_secs(5)).expect("a refusal is worth a word");
        assert!(first > 100, "{first} refused");
        assert_eq!(reads.report(t0 + Duration::from_secs(10)), None, "and not another word for a minute");
        // Two in one instant a while later: one goes out, one is refused, and that one is reported.
        assert!(reads.take(t0 + Duration::from_secs(20), true).is_ok());
        assert!(reads.take(t0 + Duration::from_secs(20), true).is_ok());
        assert!(reads.take(t0 + Duration::from_secs(20), true).is_err());
        assert_eq!(reads.report(t0 + Duration::from_secs(65)), Some(1), "then the ones since, counted from scratch");
    }

    #[test]
    fn what_a_mode_is_answerable_for_is_what_it_asked_for_itself() {
        let t0 = Instant::now();
        let mut reads = Reads::new();
        // A minute of playing, then the pause: the reads of the play are not the pause's to answer for.
        for s in 0..60 {
            assert!(reads.take(t0 + Duration::from_secs(s), false).is_ok());
        }
        let paused_at = t0 + Duration::from_secs(60);
        assert_eq!(reads.last_min(t0 + Duration::from_millis(59_500)), 60, "though the capture still counts them, which is what /api/status shows");
        assert_eq!(reads.listening_since(paused_at, paused_at), 0, "the pause has asked for nothing yet");
        assert!(reads.take(paused_at + Duration::from_millis(1), true).is_ok());
        assert_eq!(reads.listening_since(paused_at + Duration::from_secs(1), paused_at), 1);
    }

    #[test]
    fn nothing_running_means_subscribed_whatever_the_collector_is_doing() {
        assert!(should_subscribe(0, false), "an idle server: the pushes are how a play is ever noticed");
        assert!(should_subscribe(0, false), "everything paused: nothing to push about, and nothing asked for");
        assert!(!should_subscribe(1, false), "one person watching: the pushes would be the poll a second time");
        assert!(!should_subscribe(3, false));
        // The bug this whole rule is for: it cannot be decided from the mode. Reaching the
        // listening mode needs the socket to have proved itself, the proof is the list a
        // subscription brings, and unsubscribing first meant it never came. So with nothing running
        // it is subscribed even from the fallback.
        assert_eq!(session_mode(false, Mode::Poll, 0), SessionMode::Fallback);
        assert!(should_subscribe(0, false), "and it is still subscribed, which is the only way out of the fallback");
    }

    #[test]
    fn a_gap_while_paused_is_paused_time_however_long_it_is() {
        assert_eq!(attribute(1.0, false), (1.0, 0.0), "a second of watching");
        assert_eq!(attribute(60.0, true), (0.0, 60.0), "a minute between two readings of a paused play");
        assert_eq!(attribute(90.0, true), (0.0, 90.0), "and the longest gap there can be");
        // The whole point: however rarely a paused play is looked at, none of it is watch time.
        let (mut watched, mut paused) = (0.0, 0.0);
        for dt in [1.0, 60.0, 60.0, 60.0] {
            let (w, p) = attribute(dt, true);
            (watched, paused) = (watched + w, paused + p);
        }
        assert_eq!((watched, paused), (0.0, 181.0));
    }

    #[test]
    fn the_name_in_the_log_is_whoever_started_again() {
        let list = vec![sess("alice", Some("Big Buck Bunny"), true), sess("bob", Some("Sintel"), false)];
        assert_eq!(resumed_by(&list), "bob/Sintel");
        assert_eq!(resumed_by(&[sess("alice", Some("Big Buck Bunny"), true)]), "somebody", "nobody has");
    }

    fn rec(position: i64) -> PlayRecord {
        PlayRecord { position_s: Some(position), play_method: "DirectPlay".into(), ..Default::default() }
    }

    #[test]
    fn a_seek_records_where_it_came_from() {
        // The label says it for a reader; `from_s` says it for a query, which is what tells a rewind
        // from a skip ahead. Anything that is not a seek has no origin.
        let mut new = rec(900);
        let out = diff_events(&rec(100), &mut new, false, false, 5.0, 0);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].kind, out[0].position_s, out[0].from_s), ("seek", Some(900), Some(105)));
        let mut paused = rec(105);
        let out = diff_events(&rec(100), &mut paused, false, true, 5.0, 0);
        assert_eq!((out[0].kind, out[0].from_s), ("pause", None));
    }

    #[test]
    fn steady_playback_is_not_a_seek() {
        let mut new = rec(105);
        assert!(diff_events(&rec(100), &mut new, false, false, 5.0, 0).is_empty());
        assert_eq!(new.seek_count, 0);
    }

    #[test]
    fn a_play_that_settles_back_to_direct_is_not_a_transcode_every_second() {
        // The bug as it was recorded: the kept record was forced to "Transcode" after the
        // comparison, so it disagreed with every reading that followed and each one wrote another
        // event: 144 of them on one play, all saying "DirectPlay: ContainerBitrateExceedsLimit".
        let reasons = json!({ "reasons": ["ContainerBitrateExceedsLimit"] });
        let transcoding = PlayRecord { play_method: "Transcode".into(), transcode: Some(reasons.clone()), position_s: Some(100), ..Default::default() };
        // What the session says once the client has settled: direct play, the reasons still attached.
        let settled = || PlayRecord { play_method: "DirectPlay".into(), transcode: Some(reasons.clone()), position_s: Some(101), ..Default::default() };

        // Sticky first, as the collector now does it, and the readings agree: nothing to report.
        let mut new = settled();
        new.play_method = "Transcode".into();
        assert!(diff_events(&transcoding, &mut new, false, false, 1.0, 0).is_empty());
        // The same reading a second later, and the one after that: still nothing.
        let mut later = PlayRecord { position_s: Some(102), ..settled() };
        later.play_method = "Transcode".into();
        assert!(diff_events(&new, &mut later, false, false, 1.0, 0).is_empty());

        // Sticky *after* the comparison, which is what it used to do: every reading is a change.
        let mut unsticky = settled();
        let kinds: Vec<_> = diff_events(&transcoding, &mut unsticky, false, false, 1.0, 0).into_iter().map(|e| e.kind).collect();
        assert_eq!(kinds, ["transcode"], "this is the event that used to repeat for ever");

        // And a play that really does start transcoding still says so, once.
        let direct = PlayRecord { play_method: "DirectPlay".into(), position_s: Some(100), ..Default::default() };
        let mut starts = PlayRecord { position_s: Some(101), ..transcoding.clone() };
        let out = diff_events(&direct, &mut starts, false, false, 1.0, 0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].detail.as_deref(), Some("Transcode: ContainerBitrateExceedsLimit"));
        // A reason changing is news; the same reason again is not.
        let mut same = PlayRecord { position_s: Some(102), ..transcoding.clone() };
        assert!(diff_events(&starts, &mut same, false, false, 1.0, 0).is_empty());
        let mut other = PlayRecord { transcode: Some(json!({ "reasons": ["VideoCodecNotSupported"] })), position_s: Some(103), ..transcoding.clone() };
        assert_eq!(diff_events(&same, &mut other, false, false, 1.0, 0).len(), 1, "a different reason is worth a line");
    }

    /// A remux (both streams direct) is a direct stream. A reading that says "Transcode" but has lost its
    /// transcoding details for a moment (a seek restarting the job) borrows the last ones, and must then
    /// be judged by them too, or the play turns into a transcode for good at the next reading.
    #[test]
    fn a_remux_that_loses_its_transcoding_details_for_a_moment_stays_a_direct_stream() {
        let remux = json!({ "is_video_direct": true, "is_audio_direct": true, "reasons": ["ContainerNotSupported"] });
        let before = PlayRecord { play_method: "DirectStream".into(), transcode: Some(remux), position_s: Some(100), ..Default::default() };
        let mut reading = PlayRecord { play_method: "Transcode".into(), transcode: None, position_s: Some(101), ..Default::default() };
        carry_over(&before, &mut reading);
        assert_eq!(reading.play_method, "DirectStream");
        assert!(diff_events(&before, &mut reading, false, false, 1.0, 0).is_empty());
    }

    #[test]
    fn jumps_pauses_and_track_switches_are_events() {
        let mut new = rec(900);
        new.streams.subtitle_language = Some("eng".into());
        let kinds: Vec<_> = diff_events(&rec(100), &mut new, false, true, 5.0, 0).into_iter().map(|e| e.kind).collect();
        assert_eq!(kinds, ["seek", "pause", "subtitle"]);
        assert_eq!((new.seek_count, new.pause_count), (1, 1));

        // Sitting on pause does not drift into a "seek".
        let mut still = rec(900);
        assert!(diff_events(&rec(900), &mut still, true, true, 60.0, 0).is_empty());
    }
}
