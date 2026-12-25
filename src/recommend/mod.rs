//! Recommendations: films and shows each person might like, from their own history.

pub mod build;
pub mod eval;
pub mod export;
pub mod features;
pub mod pick;
pub mod score;
pub mod serve;
pub mod signals;
pub mod taste;
pub mod trending;

/// Films and shows are two engines with a shared core, and never share a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Domain {
    Movie,
    Show,
}

impl Domain {
    pub const ALL: [Domain; 2] = [Domain::Movie, Domain::Show];

    pub fn code(self) -> &'static str {
        match self {
            Domain::Movie => "movie",
            Domain::Show => "show",
        }
    }

    pub fn parse(s: &str) -> Option<Domain> {
        Domain::ALL.into_iter().find(|d| d.code() == s)
    }
}

pub mod http;

use std::time::Duration;

use tokio::sync::Notify;

use crate::state::App;

/// Somebody told the engine something (a thumb, a block, a preference): look again now, not in a minute.
static WAKE: Notify = Notify::const_new();

pub fn wake() {
    WAKE.notify_one();
}

/// What the scores are worked out from, in a few numbers: when it changes, they are worked out again.
pub fn fingerprint(c: &crate::db::rusqlite::Connection) -> anyhow::Result<String> {
    Ok(c.query_row(
        "SELECT (SELECT COUNT(*) || ':' || IFNULL(MAX(ended_at), 0) || ':' || IFNULL(SUM(duration_s), 0) FROM visible_playbacks WHERE active = 0)
             || '|' || (SELECT COUNT(*) || ':' || IFNULL(MAX(updated_at), 0) || ':' || IFNULL(SUM(removed), 0) FROM items)
             || '|' || (SELECT COUNT(*) || ':' || IFNULL(SUM(played), 0) || ':' || IFNULL(SUM(is_favorite), 0) FROM user_items)
             || '|' || (SELECT COUNT(*) FROM manual_seen)
             || '|' || (SELECT COUNT(*) || ':' || IFNULL(MAX(added_at), 0) FROM watchlist)
             || '|' || (SELECT COUNT(*) || ':' || IFNULL(SUM(is_disabled), 0) FROM users WHERE removed = 0)
             || '|' || (SELECT COUNT(*) || ':' || IFNULL(MAX(at), 0) || ':' || IFNULL(SUM(thumb), 0) || ':' || IFNULL(SUM(rating), 0) FROM rec_feedback)
             || '|' || (SELECT COUNT(*) || ':' || IFNULL(MAX(at), 0) FROM rec_blocks)
             || '|' || (SELECT COUNT(*) || ':' || IFNULL(MAX(at), 0) || ':' || IFNULL(SUM(level), 0) FROM rec_preferences)",
        [],
        |r| r.get(0),
    )?)
}

/// Keeps everybody's scores current: looks once a minute, or at once when woken, and works them all out again when
/// anything they come from has changed. Also once a day regardless, since time alone moves a taste (decay, the grace a
/// half-watched film is given).
pub async fn run(app: App) {
    let mut last: Option<(String, i64)> = None;
    loop {
        let seen = app.db.call(|c| fingerprint(c)).await;
        let now = crate::db::now();
        match seen {
            Ok(fp) if last.as_ref().is_none_or(|(f, at)| *f != fp || now - at > signals::DAY) => {
                let started = std::time::Instant::now();
                let first = last.is_none();
                match app.db.call(move |c| build::rebuild(c, &build::Params::default(), now)).await {
                    Ok(done) => {
                        let ms = started.elapsed().as_millis();
                        if first {
                            tracing::info!("recommendations worked out for {} people over {} titles in {ms} ms", done.people, done.titles);
                        } else {
                            tracing::debug!("recommendations worked out again: {} scores in {ms} ms", done.scores);
                        }
                        last = Some((fp, now));
                    }
                    Err(e) => tracing::warn!("recommendations could not be worked out: {e:#}"),
                }
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("recommendations could not look for changes: {e:#}"),
        }
        tokio::select! {
            _ = WAKE.notified() => tokio::time::sleep(Duration::from_secs(2)).await,
            _ = tokio::time::sleep(Duration::from_secs(60)) => {}
        }
    }
}
