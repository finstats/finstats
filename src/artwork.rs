//! Which picture of a title or a person is the current one. Jellyfin names every image with a tag that
//! changes when the image does, and FinStats keeps it on the row (`items.image_tag` / `backdrop_tag`,
//! `users.image_tag`). The image cache names its copy after that tag and the browser is handed it as the
//! ETag, so a poster replaced in Jellyfin is fetched again as soon as FinStats has read the new tag,
//! instead of the old one being served from the disk for a week and from the browser for another.
//!
//! The tags themselves are refreshed by the library read and, in between, by `sync_changes`: one read of what
//! Jellyfin saved since the last look, because replacing a poster saves the item but starts no library scan.

use anyhow::Result;
use crate::db::{rusqlite::Connection, rusqlite::OptionalExtension};

/// The picture a URL asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Picture {
    Primary,
    Backdrop,
    User,
}

/// The file the disk cache keeps a picture in. Without a tag it is the name the cache has always used, and the first
/// server's pictures are named by Jellyfin's id alone, as they were before an id carried its server: an update throws no
/// cache away. Another server's say which (`s2-`); a colon never gets into a file's name.
pub fn cache_name(pic: Picture, id: &str, width: u32, tag: Option<&str>) -> String {
    let own = crate::ids::bare(id);
    let id = match crate::ids::server_of(id) {
        None | Some(crate::ids::FIRST) => own.to_string(),
        Some(server) => format!("s{server}-{own}"),
    };
    let base = match pic {
        Picture::Primary => format!("item-{id}-primary-{width}"),
        Picture::Backdrop => format!("item-{id}-backdrop-{width}"),
        Picture::User => format!("user-{id}-{width}"),
    };
    match tag {
        Some(tag) => format!("{base}-{}", safe_tag(tag)),
        None => base,
    }
}

/// Jellyfin's tags are hex and pass as they are; anything else (a tag from an imported file) is hashed, so
/// no tag can name a path or an overlong file.
fn safe_tag(tag: &str) -> String {
    use sha2::{Digest, Sha256};
    if !tag.is_empty() && tag.len() <= 64 && tag.chars().all(|c| c.is_ascii_alphanumeric()) {
        tag.to_string()
    } else {
        hex::encode(&Sha256::digest(tag.as_bytes())[..12])
    }
}

/// The tag FinStats last read for a picture, if it knows the row at all.
pub fn tag_of(c: &Connection, pic: Picture, id: &str) -> Result<Option<String>> {
    let sql = match pic {
        // A title's poster, else a person's portrait: people are no titles, and keep theirs with the cast they are in.
        Picture::Primary => "SELECT COALESCE((SELECT image_tag FROM items WHERE id = ?1),
                                             (SELECT image_tag FROM item_people WHERE person_id = ?1 AND image_tag IS NOT NULL LIMIT 1))",
        Picture::Backdrop => "SELECT backdrop_tag FROM items WHERE id = ?1",
        Picture::User => "SELECT image_tag FROM users WHERE id = ?1",
    };
    Ok(c.prepare_cached(sql)?.query_row([id], |r| r.get::<_, Option<String>>(0)).optional()?.flatten())
}

/// Whether FinStats has what `id` names, and so may fetch its picture: a title, a person, a library, or a play's item or
/// show (a channel, or a title the library has not been read for yet) for the primary picture and the backdrop; a person
/// who signs in for theirs. Any other id would be fetched from Jellyfin with the administrator's key, which reaches
/// every library, those FinStats never reads included. A play counts only when FinStats saw it: an imported one's id is
/// whatever the file said, and counts once a library read has seen it. A restored one is imported too, whatever it says
/// (`playback::restored_id`).
pub fn known(c: &Connection, pic: Picture, id: &str) -> Result<bool> {
    let seen_live = crate::playback::SEEN_LIVE;
    let sql = match pic {
        Picture::Primary | Picture::Backdrop => format!(
            "SELECT EXISTS(SELECT 1 FROM items WHERE id = ?1) OR EXISTS(SELECT 1 FROM item_people WHERE person_id = ?1)
                 OR EXISTS(SELECT 1 FROM libraries WHERE id = ?1) OR EXISTS(SELECT 1 FROM visible_playbacks WHERE item_id = ?1 AND {seen_live})
                 OR EXISTS(SELECT 1 FROM visible_playbacks WHERE series_id = ?1 AND {seen_live})"
        ),
        Picture::User => "SELECT EXISTS(SELECT 1 FROM users WHERE id = ?1)".to_string(),
    };
    Ok(c.prepare_cached(&sql)?.query_row([id], |r| r.get(0))?)
}

/// Whether the picture of `id` (one `known` admits) may be shown to somebody with `access` (`access.rs`): a library they
/// may open, a title they may see, a person in at least one of those. Anything else known is a play's own item, the
/// library has nothing of it to hide.
pub fn may_show(c: &Connection, access: &crate::access::Access, id: &str) -> Result<bool> {
    if access.is_everything() {
        return Ok(true);
    }
    if c.prepare_cached("SELECT EXISTS(SELECT 1 FROM libraries WHERE id = ?1)")?.query_row([id], |r| r.get::<_, bool>(0))? {
        return Ok(access.may_see_library(id));
    }
    if c.prepare_cached("SELECT EXISTS(SELECT 1 FROM items WHERE id = ?1)")?.query_row([id], |r| r.get::<_, bool>(0))? {
        return access.may_see_item(c, id);
    }
    if c.prepare_cached("SELECT EXISTS(SELECT 1 FROM item_people WHERE person_id = ?1)")?.query_row([id], |r| r.get::<_, bool>(0))? {
        let (seen, args) = access.items_sql("i");
        let sql = format!("SELECT EXISTS(SELECT 1 FROM item_people ip LEFT JOIN items i ON i.id = ip.item_id WHERE ip.person_id = ? AND (i.id IS NULL OR {seen}))");
        let args: Vec<_> = std::iter::once(crate::db::rusqlite::types::Value::from(id.to_string())).chain(args).collect();
        return Ok(c.query_row(&sql, crate::db::rusqlite::params_from_iter(args.iter()), |r| r.get(0))?);
    }
    Ok(true)
}

/// The ETag a picture under this tag is sent with.
pub fn etag(tag: &str) -> String {
    format!("\"{}\"", safe_tag(tag))
}

/// `If-None-Match` against the ETag a picture would be sent with.
pub fn not_modified(if_none_match: Option<&str>, etag: &str) -> bool {
    if_none_match.is_some_and(|h| h.split(',').map(str::trim).any(|t| t == "*" || t.trim_start_matches("W/") == etag))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        crate::db::test_conn()
    }

    #[test]
    fn a_replaced_poster_is_cached_under_a_new_name() {
        let id = "0123456789abcdef0123456789abcdef";
        let old = cache_name(Picture::Primary, id, 300, Some("aaa111"));
        let new = cache_name(Picture::Primary, id, 300, Some("bbb222"));
        assert_ne!(old, new, "the new poster would be served the old file");
        assert_ne!(cache_name(Picture::Backdrop, id, 300, Some("aaa111")), old);
        assert_ne!(cache_name(Picture::Primary, id, 480, Some("aaa111")), old);
        // Untagged, a picture keeps the name it always had, so an existing cache is not thrown away.
        assert_eq!(cache_name(Picture::Primary, id, 300, None), format!("item-{id}-primary-300"));
        assert_eq!(cache_name(Picture::Backdrop, id, 1280, None), format!("item-{id}-backdrop-1280"));
        assert_eq!(cache_name(Picture::User, id, 96, None), format!("user-{id}-96"));
    }

    /// A file's name holds no colon (a data folder on a Windows disk cannot have one), the first server's pictures keep
    /// the names they had before ids carried a server, so an update throws no cache away, and another server's never
    /// share a name with them.
    #[test]
    fn a_picture_is_cached_under_its_servers_own_name() {
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(cache_name(Picture::Primary, &format!("1:{id}"), 300, None), format!("item-{id}-primary-300"));
        assert_eq!(cache_name(Picture::User, &format!("1:{id}"), 96, Some("aaa111")), format!("user-{id}-96-aaa111"));
        assert_eq!(cache_name(Picture::Primary, &format!("2:{id}"), 300, None), format!("item-s2-{id}-primary-300"));
        assert_eq!(cache_name(Picture::Backdrop, &format!("12:{id}"), 1280, Some("aaa111")), format!("item-s12-{id}-backdrop-1280-aaa111"));
        for pic in [Picture::Primary, Picture::Backdrop, Picture::User] {
            for server in [1, 2, 12] {
                assert!(!cache_name(pic, &format!("{server}:{id}"), 300, Some("aaa111")).contains(':'));
            }
        }
    }

    #[test]
    fn a_tag_never_leads_out_of_the_cache_folder() {
        // A tag can come from an imported file, not only from Jellyfin.
        let name = cache_name(Picture::Primary, "abc", 300, Some("../../etc/passwd"));
        assert!(!name.contains('/') && !name.contains(".."), "{name}");
        assert_ne!(name, cache_name(Picture::Primary, "abc", 300, None));
        assert!(cache_name(Picture::Primary, "abc", 300, Some(&"f".repeat(4000))).len() < 200);
    }

    #[test]
    fn the_tag_is_read_from_the_row_the_picture_belongs_to() {
        let c = db();
        c.execute("INSERT INTO items(id, library_id, type, name, image_tag, backdrop_tag, updated_at) VALUES ('m1', 'lib', 'Movie', 'Big Buck Bunny', 'p1', 'b1', 1)", []).unwrap();
        c.execute("INSERT INTO users(id, name, is_admin, image_tag, updated_at) VALUES ('u1', 'alice', 0, 'u-tag', 1)", []).unwrap();
        assert_eq!(tag_of(&c, Picture::Primary, "m1").unwrap().as_deref(), Some("p1"));
        assert_eq!(tag_of(&c, Picture::Backdrop, "m1").unwrap().as_deref(), Some("b1"));
        assert_eq!(tag_of(&c, Picture::User, "u1").unwrap().as_deref(), Some("u-tag"));
        assert_eq!(tag_of(&c, Picture::Primary, "nobody-knows").unwrap(), None);
        // A person is no title: their portrait's tag is kept with the cast they are in.
        c.execute("INSERT INTO item_people(item_id, person_id, kind, name, sort, has_image, image_tag) VALUES ('m1', 'p1', 'Actor', 'alice', 0, 1, 'face-1')", []).unwrap();
        assert_eq!(tag_of(&c, Picture::Primary, "p1").unwrap().as_deref(), Some("face-1"));
    }

    /// A picture is fetched only for something FinStats has: a title, a person, a library, a play (its item or its show) or
    /// somebody. Any 32 hex digits were fetched with the administrator's key, a photo in a library FinStats never reads
    /// included, and each unknown one left a file in the cache.
    #[test]
    fn a_picture_is_fetched_only_for_what_finstats_has() {
        let c = db();
        c.execute_batch(
            "INSERT INTO items(id, type, name, updated_at) VALUES ('film', 'Movie', 'Big Buck Bunny', 1);
             INSERT INTO item_people(item_id, person_id, kind, name, sort, has_image) VALUES ('film', 'actor', 'Actor', 'Alice', 0, 1);
             INSERT INTO libraries(id, name, updated_at) VALUES ('films', 'Films', 1);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s)
               VALUES ('live', 'alice', 'alice', 'channel', 'News', 'TvChannel', 'show', 1, 2, 1);
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, deleted_at)
               VALUES ('live', 'alice', 'alice', 'binned', 'Sintel', 'Movie', 1, 2, 1, 3);
             INSERT INTO users(id, name, updated_at) VALUES ('alice', 'alice', 1);",
        )
        .unwrap();
        for id in ["film", "actor", "films", "channel", "show"] {
            assert!(known(&c, Picture::Primary, id).unwrap(), "{id}");
        }
        assert!(known(&c, Picture::Backdrop, "film").unwrap());
        assert!(known(&c, Picture::User, "alice").unwrap());
        for (pic, id) in [(Picture::Primary, "photo"), (Picture::Primary, "binned"), (Picture::User, "film"), (Picture::Primary, "alice")] {
            assert!(!known(&c, pic, id).unwrap(), "{id}");
        }
        // An imported play's id is whatever the file said: anybody allowed to import could name an item of a library
        // FinStats never reads. It counts once a library read has seen it.
        c.execute_batch(
            "INSERT INTO playbacks(source, source_id, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s)
               VALUES ('jellystat', 'j1', 'alice', 'alice', 'hidden', 'Private', 'Episode', 'hidden-show', 1, 2, 1);",
        )
        .unwrap();
        assert!(!known(&c, Picture::Primary, "hidden").unwrap() && !known(&c, Picture::Primary, "hidden-show").unwrap());
        // A restored play says FinStats saw it, and the file could say anything: it is imported too.
        c.execute_batch(
            "INSERT INTO playbacks(source, source_id, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s)
               VALUES ('live', 'restored:alice:1:2', 'alice', 'alice', 'restored', 'Private', 'Episode', 'restored-show', 1, 2, 1);",
        )
        .unwrap();
        assert!(!known(&c, Picture::Primary, "restored").unwrap() && !known(&c, Picture::Primary, "restored-show").unwrap());
    }

    #[test]
    fn a_browser_holding_the_current_picture_is_told_so() {
        assert!(not_modified(Some("\"abc-300\""), "\"abc-300\""));
        assert!(not_modified(Some("W/\"abc-300\""), "\"abc-300\""));
        assert!(not_modified(Some("\"x\", \"abc-300\""), "\"abc-300\""));
        assert!(not_modified(Some("*"), "\"abc-300\""));
        assert!(!not_modified(Some("\"abd-300\""), "\"abc-300\""), "a replaced poster is sent again");
        assert!(!not_modified(None, "\"abc-300\""));
    }

    /// FinStats follows Jellyfin: a person kept out of a library is not shown its pictures, nor a poster or portrait of a
    /// title hidden from them; what is theirs to see stays, a play's own item among it.
    #[test]
    fn a_picture_of_what_jellyfin_hides_from_a_person_is_not_theirs_to_see() {
        let c = db();
        c.execute_batch(
            "INSERT INTO libraries(id, name, updated_at) VALUES ('films', 'Films', 0), ('adult', 'Late films', 0);
             INSERT INTO items(id, library_id, type, name, removed, updated_at) VALUES ('bbb', 'films', 'Movie', 'Big Buck Bunny', 0, 0), ('late', 'adult', 'Movie', 'Elephants Dream', 0, 0);
             INSERT INTO item_people(item_id, person_id, kind, name, sort) VALUES ('late', 'p1', 'Actor', 'Proog', 0), ('bbb', 'p2', 'Actor', 'Bunny', 0), ('late', 'p2', 'Actor', 'Bunny', 1);
             INSERT INTO users(id, name, is_admin, updated_at, access_all, access_libraries) VALUES ('bob', 'bob', 0, 0, 0, '[\"films\"]');",
        )
        .unwrap();
        let bob = crate::access::Access::of(&c, "bob", false).unwrap();
        let shown = |id: &str| may_show(&c, &bob, id).unwrap();
        assert_eq!([shown("bbb"), shown("films"), shown("p2"), shown("channel-1")], [true; 4]);
        assert_eq!([shown("late"), shown("adult"), shown("p1")], [false; 3]);
        assert!(may_show(&c, &crate::access::Access::everything(), "late").unwrap());
    }
}
