//! Ids that carry their server ("Servers" in DECISIONS.md). Jellyfin makes an item's id from its type and its path, so
//! two servers that mount the same folders give one id to two different titles. FinStats therefore keeps every id
//! Jellyfin gave it with the server's number in front: `c41d77aa…` of server 1 is stored as `1:c41d77aa…`. That is the
//! id everywhere inside FinStats: in every table, in memory, in the API's answers and in the pages' addresses.
//!
//! The three edges are here and nowhere else:
//! - an id that arrives from a server (an answer, a socket message, an import file, a backup from before 2.5.0) gets
//!   its server in front with [`stored`];
//! - an id somebody asks FinStats about (a path, a query, a body) is read with [`asked`], where one without a server
//!   is the first server's, so an address saved before 2.5.0 still opens;
//! - an id FinStats sends to Jellyfin loses the server with [`bare`].
//!
//! Users, titles (films, shows, seasons, episodes, tracks, albums), libraries and people have such ids, and so do the
//! stand-ins of imported Plex history (`plex:12` is stored as `1:plex:12`). A device's id is the app's own and has
//! none, and neither has anything FinStats numbers itself.

/// The first server: the one every install has, and until a second can be added, the only one. Every edge that has no
/// server to ask names this one, so the places that must learn to ask are the places that name it.
pub const FIRST: i64 = 1;

/// Jellyfin writes an id with and without dashes, in either case, depending on the endpoint. This is one written one
/// way and nothing more: for an id that goes straight back to the server it came from and is never kept.
pub fn plain(id: &str) -> String {
    id.chars().filter(|c| *c != '-').map(|c| c.to_ascii_lowercase()).collect()
}

/// Where the server's number ends, when `id` begins with one: digits (no leading zero), then a colon. A colon alone
/// says nothing: a stand-in (`plex:12`, `plex:12:0f3a…`) has colons and no server.
fn server_end(id: &str) -> Option<usize> {
    let digits = id.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0 && !id.starts_with('0') && id.as_bytes().get(digits) == Some(&b':')).then_some(digits)
}

/// The server an id names, if it names one.
pub fn server_of(id: &str) -> Option<i64> {
    server_end(id).and_then(|end| id[..end].parse().ok())
}

/// An id from `server`, as FinStats keeps it: normalised, with `server` in front. Which server that is, is FinStats' to
/// say, by where the id arrived, never the sender's: an id that comes with another number and a colon in front (a row of
/// an import file, a session a server reports) is that server's own odd id and is kept under `server` like any other,
/// or a file could put history under a server FinStats does not follow, where it is nobody's. One that already has
/// `server` in front is left as it is, so an id may pass an edge twice, and nothing stays nothing.
pub fn stored(server: i64, id: &str) -> String {
    let own = plain(match server_end(id) {
        Some(end) if id[..end].parse() == Ok(server) => &id[end + 1..],
        _ => id,
    });
    if own.is_empty() { own } else { format!("{server}:{own}") }
}

/// An id from the first server, as FinStats keeps it. It stands wherever an id arrives and nothing says which server
/// sent it: until a second server can be added, that is every arrival there is.
pub fn from_first(id: &str) -> String {
    stored(FIRST, id)
}

/// An id somebody asked about, as FinStats keeps it. One without a server is the first server's: every address, script
/// and saved link from before ids carried one meant the only server there was.
///
/// Whoever asks may name the server, and one FinStats does not follow has nothing under it. The number is read from
/// the id as it was written, before anything is taken out of it.
pub fn asked(id: &str) -> String {
    let id = id.trim();
    match server_end(id) {
        Some(end) => format!("{}:{}", &id[..end], plain(&id[end + 1..])),
        None => stored(FIRST, id),
    }
}

/// The id as its own server knows it: without the server in front.
pub fn bare(id: &str) -> &str {
    match server_end(id) {
        Some(end) => &id[end + 1..],
        None => id,
    }
}

/// Whether this is an id as Jellyfin makes them, kept as FinStats keeps them: a server, then 32 hex digits. A picture,
/// a theme song and a mark on an episode are only ever asked of such an id, never of a stand-in or of free text.
pub fn is_jellyfins(id: &str) -> bool {
    let own = bare(id);
    server_end(id).is_some() && own.len() == 32 && own.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_from_a_server_is_kept_with_the_server_in_front() {
        assert_eq!(stored(1, "C41D77AA-0000-4000-8000-00000000BEEF"), "1:c41d77aa00004000800000000000beef");
        assert_eq!(stored(1, "c41d77aa"), "1:c41d77aa");
        assert_eq!(stored(2, "c41d77aa"), "2:c41d77aa", "the same id on another server is another id");
        assert_eq!(stored(12, "AB-CD"), "12:abcd");
        assert_eq!(stored(1, ""), "", "nothing stays nothing, so a caller that drops empty ids still does");
    }

    #[test]
    fn an_id_that_already_names_its_server_is_left_alone() {
        assert_eq!(stored(1, "1:c41d77aa"), "1:c41d77aa", "never 1:1:…");
        assert_eq!(stored(1, &stored(1, "plex:12")), "1:plex:12");
        assert_eq!(stored(12, &stored(12, "C41D-77AA")), "12:c41d77aa");
    }

    /// Which server an id is from is FinStats' to say, by where it arrived: a sender that writes a number and a colon
    /// in front of an id (a row of an import file, a session a server reports) has written an odd id of its own, not a
    /// play on another server.
    #[test]
    fn an_arriving_id_cannot_name_another_server() {
        assert_eq!(stored(1, "2:c41d77aa"), "1:2:c41d77aa", "what server 1 calls 2:c41d77aa is server 1's");
        assert_eq!(from_first("2:C41D77AA-00"), "1:2:c41d77aa00");
        assert_eq!(server_of(&from_first("3:c41d77aa")), Some(1));
        assert_eq!(stored(2, "1:c41d77aa"), "2:1:c41d77aa");
        assert_eq!(bare(&stored(1, "2:c41d77aa")), "2:c41d77aa", "and goes back to its server as the server wrote it");
        // The server is read from the id as it was written: a dash is not taken out first to make one.
        assert_eq!(stored(1, "-1:c41d77aa"), "1:1:c41d77aa");
        assert_eq!(stored(1, "1-:c41d77aa"), "1:1:c41d77aa");
        assert_eq!(stored(1, "1:"), "", "a server and nothing is nothing");
    }

    /// Somebody asking names the server themselves, and one FinStats does not follow has nothing under it.
    #[test]
    fn what_somebody_asks_about_names_its_server_as_written() {
        assert_eq!(asked("2:C41D-77AA"), "2:c41d77aa");
        assert_ne!(asked("-1:c41d77aa"), "1:c41d77aa", "a dash before the number does not make it the first server's id");
        assert_ne!(asked("1-:c41d77aa"), "1:c41d77aa");
        assert_eq!(asked("1:C41D-77AA"), "1:c41d77aa");
    }

    #[test]
    fn a_colon_alone_is_not_a_server() {
        // A stand-in for a Plex title has colons and belongs to no server until it is given one.
        assert_eq!(stored(1, "plex:12"), "1:plex:12");
        assert_eq!(stored(1, "plex:12:0f3a9c11d2e4"), "1:plex:12:0f3a9c11d2e4");
        assert_eq!(server_of("plex:12"), None);
        assert_eq!(server_of("1:plex:12"), Some(1));
        assert_eq!(server_of("c41d77aa"), None);
        assert_eq!(server_of("12:c41d77aa"), Some(12));
        assert_eq!(server_of(":c41d77aa"), None);
        assert_eq!(server_of("01:c41d77aa"), None, "a number FinStats would never give");
        assert_eq!(server_of("1"), None);
        assert_eq!(server_of(""), None);
    }

    #[test]
    fn what_somebody_asks_about_without_a_server_is_the_first_servers() {
        assert_eq!(asked("C41D-77AA"), "1:c41d77aa", "an address saved before 2.5.0");
        assert_eq!(asked("1:c41d77aa"), "1:c41d77aa");
        assert_eq!(asked("2:C41D77AA"), "2:c41d77aa");
        assert_eq!(asked(" c41d77aa "), "1:c41d77aa");
        assert_eq!(asked("plex:12"), "1:plex:12");
        assert_eq!(asked(""), "");
        assert_eq!(asked("  "), "");
    }

    #[test]
    fn an_id_as_jellyfin_makes_them_is_a_server_and_32_hex_digits() {
        let id = "c41d77aa00004000800000000000beef";
        assert!(is_jellyfins(&format!("1:{id}")));
        assert!(is_jellyfins(&asked(id)), "an old address is read as the first server's before it is judged");
        assert!(!is_jellyfins(id), "one without a server is not one FinStats keeps");
        assert!(!is_jellyfins(&format!("1:{}", &id[1..])), "31 digits");
        assert!(!is_jellyfins(&format!("1:{id}0")), "33 digits");
        assert!(!is_jellyfins("1:plex:12"));
        assert!(!is_jellyfins(&format!("1:{}", "g".repeat(32))));
        assert!(!is_jellyfins(""));
    }

    #[test]
    fn an_id_goes_back_to_its_server_without_the_server() {
        assert_eq!(bare("1:c41d77aa"), "c41d77aa");
        assert_eq!(bare("12:c41d77aa"), "c41d77aa");
        assert_eq!(bare("c41d77aa"), "c41d77aa", "one that never had a server is as it was");
        assert_eq!(bare("1:plex:12:0f3a"), "plex:12:0f3a");
        assert_eq!(bare("plex:12"), "plex:12");
        assert_eq!(bare(""), "");
        for id in ["c41d77aa", "plex:12", "plex:12:0f3a"] {
            assert_eq!(bare(&stored(3, id)), id, "there and back");
        }
    }
}
