//! Fetch missing portraits (2.4.0): the one thing FinStats writes to Jellyfin. Some Jellyfin servers never attach a
//! picture to people they saved long ago, and Jellyfin's own refresh does not mend them. This job, started by hand by an
//! administrator, asks Jellyfin for each person FinStats knows without a portrait: the first picture its providers
//! offer is downloaded onto the person (`RemoteImages/Download`). Where they offer none, which is the bug (a TheTVDB
//! picture exists, but only Jellyfin's Identify search shows it), the person is searched for by name and a picture is
//! taken only from a result carrying one of their own provider ids, then downloaded the same way. A download is the
//! only write: nothing else on Jellyfin is ever changed.

use anyhow::{Result, bail};
use crate::db::rusqlite::{self, Connection};
use crate::i18n;
use crate::jellyfin::Jellyfin;
use crate::state::App;
use serde_json::Value;

/// The job's id in `state::TASK_IDS`.
pub const TASK: &str = "people_images";

/// The people in the library with no portrait, as `(id, name)`: the ones credited on the most titles first, so a job
/// stopped half way has mended the faces seen most.
pub fn missing(c: &Connection) -> Result<Vec<(String, String)>> {
    let mut st = c.prepare(
        "SELECT p.person_id, MAX(p.name) FROM item_people p JOIN items i ON i.id = p.item_id AND i.removed = 0
         GROUP BY p.person_id HAVING MAX(p.has_image) = 0 ORDER BY COUNT(DISTINCT p.item_id) DESC, p.person_id",
    )?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn is_web(u: &&str) -> bool {
    u.starts_with("https://") || u.starts_with("http://")
}

/// The first picture in Jellyfin's `/Items/{id}/RemoteImages` answer that is a web address; never a path on the server.
pub fn first_remote_image(answer: &Value) -> Option<String> {
    answer["Images"].as_array()?.iter().filter_map(|i| i["Url"].as_str()).find(is_web).map(str::to_string)
}

/// The picture of the first result of a search by name (`/Items/RemoteSearch/Person`) that carries one of the person's
/// own provider ids (`own`, Jellyfin's `ProviderIds`): a namesake's picture is never taken.
pub fn picture_of(results: &Value, own: &Value) -> Option<String> {
    let own: Vec<(String, &str)> = own.as_object()?.iter().filter_map(|(k, v)| Some((k.to_ascii_lowercase(), v.as_str().filter(|v| !v.is_empty())?))).collect();
    results.as_array()?.iter().find_map(|r| {
        let theirs = r["ProviderIds"].as_object()?;
        let same = theirs.iter().any(|(k, v)| v.as_str().is_some_and(|v| !v.is_empty() && own.iter().any(|(ok, ov)| *ok == k.to_ascii_lowercase() && *ov == v)));
        r["ImageUrl"].as_str().filter(|u| same && is_web(u)).map(str::to_string)
    })
}

/// How many people in a row may go unanswered before the job stops: a key Jellyfin refuses, or a Jellyfin that cannot
/// write, fails every one of them the same way.
const GIVE_UP_AFTER: usize = 5;

/// Starts the job; false when it is already running or Jellyfin is not set up.
pub fn spawn(app: &App) -> bool {
    let Some(jf) = app.jellyfin() else { return false };
    if !app.tasks.try_start(TASK, &i18n::t("server.sync.starting", &[])) {
        return false;
    }
    let app = app.clone();
    tokio::spawn(i18n::carry(async move {
        let work = app.clone();
        let outcome = crate::schedule::caught(async move { run(&work, &jf).await }).await;
        if let Err(e) = &outcome {
            crate::notify::task_failed(&app, TASK, &format!("{e:#}")).await;
        }
        // The portraits Jellyfin saved reach FinStats the way any change made there does; started before this job
        // says it is done, so whoever waits for it finds the look for changes already going.
        if outcome.as_ref().is_ok_and(|(_, n)| *n > 0) {
            crate::sync::spawn(&app, "sync_changes");
        }
        app.tasks.finish(TASK, outcome.map(|(m, _)| (m, None)));
    }));
    true
}

/// People asked for their provider ids at a time.
const IDS_AT_ONCE: usize = 50;

/// One pass over everybody without a portrait: `(what it did, how many portraits Jellyfin downloaded)`.
async fn run(app: &App, jf: &Jellyfin) -> Result<(String, usize)> {
    let people = app.db.call(|c| missing(c)).await?;
    if people.is_empty() {
        return Ok((i18n::t("server.portraits.none_missing", &[]), 0));
    }
    let total = people.len();
    let (mut downloaded, mut none, mut failed, mut in_a_row) = (0usize, 0usize, 0usize, 0usize);
    for (chunk_at, chunk) in people.chunks(IDS_AT_ONCE).enumerate() {
        let ids: Vec<String> = chunk.iter().map(|(id, _)| id.clone()).collect();
        let own = jf.provider_ids(&ids).await.unwrap_or_default();
        for (n, (id, name)) in chunk.iter().enumerate() {
            let done = chunk_at * IDS_AT_ONCE + n;
            app.tasks.update(TASK, i18n::t("server.portraits.progress", &[("done", done.into()), ("total", total.into())]), Some(done as f64 / total as f64));
            let asked = async {
                let url = match jf.remote_portrait(id).await? {
                    Some(url) => Some(url),
                    None => match own.get(id) {
                        Some(ids) => picture_of(&jf.search_person(id, name).await?, ids),
                        None => None,
                    },
                };
                match url {
                    Some(url) => jf.download_portrait(id, &url).await.map(|()| true),
                    None => Ok(false),
                }
            };
            match asked.await {
                Ok(true) => downloaded += 1,
                Ok(false) => none += 1,
                Err(e) => {
                    tracing::warn!("no portrait for {name} ({id}): {e:#}");
                    failed += 1;
                    in_a_row += 1;
                    if in_a_row >= GIVE_UP_AFTER && downloaded + none == 0 {
                        bail!(i18n::t("server.portraits.gave_up", &[("count", in_a_row.into()), ("error", format!("{e:#}").into())]));
                    }
                    continue;
                }
            }
            in_a_row = 0;
        }
    }
    tracing::info!("portraits: {downloaded} downloaded, {none} with none to find, {failed} not answered, of {total}");
    let said = i18n::t("server.portraits.done", &[("downloaded", downloaded.into()), ("none", none.into()), ("failed", failed.into())]);
    Ok((said, downloaded))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for m in crate::db::MIGRATIONS {
            c.execute_batch(m).unwrap();
        }
        c
    }

    fn credit(c: &Connection, item: &str, person: &str, has_image: i64) {
        c.execute("INSERT OR IGNORE INTO items(id, type, name, removed, updated_at) VALUES (?1, 'Movie', ?1, 0, 0)", [item]).unwrap();
        c.execute("INSERT INTO item_people(item_id, person_id, kind, name, sort, has_image) VALUES (?1, ?2, 'Actor', ?2, 0, ?3)", rusqlite::params![item, person, has_image]).unwrap();
    }

    #[test]
    fn the_people_without_a_portrait_are_asked_for_most_credited_first() {
        let c = db();
        credit(&c, "m1", "solo", 0);
        credit(&c, "m1", "busy", 0);
        credit(&c, "m2", "busy", 0);
        credit(&c, "m1", "pictured", 1);
        credit(&c, "m3", "gone", 0);
        c.execute("UPDATE items SET removed = 1 WHERE id = 'm3'", []).unwrap();
        let ids: Vec<String> = missing(&c).unwrap().into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, ["busy", "solo"], "a person with a portrait, or only in a removed title, is left alone");
    }

    #[test]
    fn a_person_with_a_portrait_on_any_title_has_one() {
        let c = db();
        credit(&c, "m1", "ada", 0);
        credit(&c, "m2", "ada", 1);
        assert!(missing(&c).unwrap().is_empty());
    }

    /// A search by name finds namesakes; only a result carrying one of the person's own ids is them (measured on a real
    /// server: 34 of 40 people without a portrait had a TheTVDB result with their own TVDB id and a picture).
    #[test]
    fn a_found_picture_is_taken_only_from_a_result_with_the_persons_own_id() {
        let own = json!({ "Tmdb": "11", "Tvdb": "22", "Imdb": "nm1" });
        let results = json!([
            { "Name": "Scott Heming", "ProviderIds": { "Tvdb": "99" }, "ImageUrl": "https://artworks.thetvdb.com/namesake.jpg" },
            { "Name": "Scott Heming", "ProviderIds": { "Tmdb": "11" } },
            { "Name": "Scott Heming", "ProviderIds": { "Tvdb": "22" }, "ImageUrl": "https://artworks.thetvdb.com/him.jpg" },
        ]);
        assert_eq!(picture_of(&results, &own).as_deref(), Some("https://artworks.thetvdb.com/him.jpg"));
        assert_eq!(picture_of(&json!([{ "ProviderIds": { "tvdb": "22" }, "ImageUrl": "https://a/x.jpg" }]), &own).as_deref(), Some("https://a/x.jpg"), "an id's provider in any case");
        assert_eq!(picture_of(&results, &json!({ "Tvdb": "5" })), None, "nobody with their id: no picture rather than a namesake's");
        assert_eq!(picture_of(&results, &json!({})), None, "a person with no ids is never matched");
        assert_eq!(picture_of(&json!([{ "ProviderIds": { "Tvdb": "22" }, "ImageUrl": "/etc/passwd" }]), &own), None, "a web address only");
        assert_eq!(picture_of(&json!([{ "ProviderIds": { "Tvdb": "" }, "ImageUrl": "https://a/x.jpg" }]), &json!({ "Tvdb": "" })), None, "an empty id matches nothing");
    }

    #[test]
    fn only_a_web_address_is_downloaded() {
        let answer = json!({ "Images": [{ "Url": "/config/metadata/x.jpg" }, { "Url": "https://image.tmdb.org/t/p/original/a.jpg" }], "TotalRecordCount": 2 });
        assert_eq!(first_remote_image(&answer).as_deref(), Some("https://image.tmdb.org/t/p/original/a.jpg"));
        assert_eq!(first_remote_image(&json!({ "Images": [], "TotalRecordCount": 0 })), None);
        assert_eq!(first_remote_image(&json!({})), None);
    }
}
