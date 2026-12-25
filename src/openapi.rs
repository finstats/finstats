//! The API's description of itself, `GET /api/openapi.json`: OpenAPI 3.1, made from the one table every request is judged
//! by (`grants::ROUTES`), so it says what a route takes from a key because that is what is asked of it.

use axum::Json;
use serde_json::{Map, Value, json};

use crate::auth::AuthUser;
use crate::grants::{self, Level, ROUTES, Route, Takes};
use crate::state::ApiResult;

/// `GET /api/openapi.json`.
pub async fn openapi(_user: AuthUser) -> ApiResult {
    Ok(Json(describe()))
}

/// A value a route reads, from its address or its body.
struct Field {
    name: &'static str,
    kind: Kind,
    /// Required in a body; nothing in an address is.
    required: bool,
    what: &'static str,
}

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Number,
    Flag,
    Texts,
    OneOf(&'static [&'static str]),
    Object,
    Objects,
}

const fn q(name: &'static str, kind: Kind, what: &'static str) -> Field {
    Field { name, kind, required: false, what }
}
const fn must(name: &'static str, kind: Kind, what: &'static str) -> Field {
    Field { name, kind, required: true, what }
}

const DAYS: Field = q("days", Kind::Number, "The last so many days; 0 or nothing is all time");
const FROM: Field = q("from", Kind::Text, "The first day of a span, such as 2026-10-01; days in the server's time zone, and in place of days");
const TO: Field = q("to", Kind::Text, "The last day of a span, included; nothing is today");
const USERS: Field = q("user_id", Kind::Text, "One person's id, or several with commas; nothing is everybody the caller may see");
const LIBRARY: Field = q("library_id", Kind::Text, "One library's id");
const PAGE: Field = q("page", Kind::Number, "Which page, from 1");
const PER_PAGE: Field = q("per_page", Kind::Number, "Rows on a page");
const SORT: Field = q("sort", Kind::Text, "The column to sort by; one it does not know is the standard order");
const DIR: Field = q("dir", Kind::OneOf(&crate::stats::DIRS), "Which way");
const WORDS: Field = q("q", Kind::Text, "Words to look for");
const WIDTH: Field = q("w", Kind::Number, "The width wanted, in pixels");
const YEAR: [Field; 3] = [
    q("year", Kind::Text, "Which year; nothing is the newest"),
    q("user_id", Kind::Text, "Somebody else's year, for an administrator"),
    q("scope", Kind::OneOf(&["user", "server"]), "The whole server's year, for an administrator"),
];
const FILTERS: &[Field] = &[DAYS, FROM, TO, USERS, LIBRARY];
const OF_DAYS: &[Field] = &[DAYS];

/// What each route reads from its address, where it reads anything. A test holds it to the handlers' own words for it.
const QUERIES: &[(&str, &[Field])] = &[
    ("/stats/overview", FILTERS),
    ("/stats/top", &[DAYS, FROM, TO, USERS, LIBRARY, q("kind", Kind::OneOf(&crate::stats::TOP_KINDS), "The most watched of what"), q("limit", Kind::Number, "How many"), q("sort", Kind::OneOf(&crate::stats::TOP_SORTS), "By time watched, plays or viewers")]),
    ("/stats/heatmap", FILTERS),
    ("/stats/playback", FILTERS),
    ("/stats/insights", &[DAYS, FROM, TO, USERS, LIBRARY, q("parts", Kind::Text, "Only these parts, with commas")]),
    ("/stats/split", &[DAYS, FROM, TO, USERS, LIBRARY, q("group", Kind::OneOf(&["client", "user", "source_resolution", "stream_resolution", "day", "month"]), "Plays by what; required"), q("by", Kind::OneOf(&crate::stats::SPLIT_BY), "Split by what"), q("sort", Kind::OneOf(&["plays", "watch"]), "By plays, or by time watched"), q("limit", Kind::Number, "How many rows, 1 to 50")]),
    ("/stats/spans", &[USERS, LIBRARY]),
    ("/stats/files", FILTERS),
    ("/stats/groups", FILTERS),
    ("/library/insights", &[q("library_id", Kind::Text, "One library's id, or several with commas")]),
    ("/library/recent", &[q("limit", Kind::Number, "How many, 1 to 60"), q("kind", Kind::OneOf(&crate::recent::KINDS), "One kind alone")]),
    ("/recap", &YEAR),
    ("/recap/cards/{chapter}", &YEAR),
    ("/recap/cards.zip", &YEAR),
    ("/changelog", &[q("from", Kind::Text, "The release the answer begins at; nothing is the newest"), q("limit", Kind::Number, "How many releases it tells in full, 1 to 50; nothing is 2")]),
    ("/activity", &[
        DAYS, FROM, TO, USERS, LIBRARY, PAGE, PER_PAGE, WORDS,
        q("method", Kind::Text, "How it was played, several with commas: DirectPlay, DirectStream, Transcode"),
        q("type", Kind::Text, "What was played, several with commas: Movie, Episode, Audio, Other"),
        q("item_id", Kind::Text, "Plays of one title"),
        q("series_id", Kind::Text, "Plays of one show"),
        q("source", Kind::Text, "Where the play was recorded, several with commas: live, jellystat, streamystats, tautulli"),
        q("sort", Kind::OneOf(&["when", "user", "title", "watched", "progress", "client", "method", "ip"]), "The column to sort by"),
        DIR,
        q("deleted", Kind::Number, "1 for the plays in the trash"),
        q("watched", Kind::Number, "1 for plays that were finished"),
    ]),
    ("/users", FILTERS),
    ("/users/{id}", &[DAYS, FROM, TO, LIBRARY]),
    ("/users/{id}/timeline", &[q("before", Kind::Text, "Where the last page ended"), q("limit", Kind::Number, "How many"), q("libraries", Kind::Text, "Only these libraries, with commas")]),
    ("/libraries", &[DAYS, FROM, TO, USERS]),
    ("/libraries/{id}", &[DAYS, FROM, TO, USERS]),
    ("/libraries/{id}/titles", &[q("type", Kind::Text, "One kind of title"), WORDS, q("sort", Kind::OneOf(&["name", "year", "added", "size"]), "The column to sort by"), DIR, PAGE]),
    ("/items/{id}", &[DAYS, FROM, TO, USERS]),
    ("/people", &[q("kind", Kind::Text, "Actors or directors alone"), WORDS, SORT, DIR, PAGE]),
    ("/people/{id}", &[DAYS, FROM, TO, USERS, LIBRARY]),
    ("/search", &[WORDS, q("limit", Kind::Number, "How many of each")]),
    ("/events", &[PAGE, PER_PAGE, WORDS, q("type", Kind::Text, "One kind of entry"), q("sort", Kind::OneOf(&["when", "event", "type", "user"]), "The column to sort by"), DIR]),
    ("/audit", &[PAGE, PER_PAGE, WORDS, q("kind", Kind::Text, "One kind of entry"), q("user_id", Kind::Text, "What one person did"), q("sort", Kind::OneOf(&["when", "kind", "user", "outcome"]), "The column to sort by"), DIR]),
    ("/calendar.ics", &[
        q("key", Kind::Text, "The key itself, for a calendar app that cannot send a header: only a key that opens the calendar feed and nothing else"),
        q("days", Kind::Number, "How far ahead, 1 to 90 days"),
        q("mine", Kind::OneOf(&["1"]), "1 for only what you watch"),
    ]),
    ("/upcoming.ics", &UPCOMING),
    ("/upcoming", &UPCOMING),
    ("/security", &[DAYS, FROM, TO, USERS]),
    ("/security/alerts", &[q("status", Kind::OneOf(&crate::security::ALERT_STATUSES), "Which alerts; open when nothing is said"), USERS, PAGE, PER_PAGE]),
    ("/img/item/{id}", &[q("kind", Kind::OneOf(&["primary", "backdrop"]), "The poster or the backdrop"), WIDTH]),
    ("/img/user/{id}", &[WIDTH]),
    ("/img/arr/{service_id}/{media_id}", &[WIDTH]),
    ("/requests", &[q("status", Kind::OneOf(&crate::pipeline::REQUEST_STATUSES), "Requests this far along; nothing is all of them"), USERS, WORDS, SORT, DIR, PAGE, PER_PAGE]),
    ("/requests/summary", &[DAYS, USERS]),
    ("/downloads", &[q("live", Kind::OneOf(&["1"]), "1 while a page shows it: read every few seconds for a while")]),
    ("/downloads/history", OF_DAYS),
    ("/notifications/history", &[q("limit", Kind::Number, "How many, at most 200")]),
    ("/library/missing/{id}/candidates", &[WORDS]),
    ("/library/health", &[LIBRARY]),
    ("/library/health/findings", &[q("kind", Kind::Text, "One kind of finding"), LIBRARY, q("dismissed", Kind::OneOf(&["1"]), "1 for the dismissed ones"), SORT, DIR, PAGE]),
    ("/me/recommendations", &[
        q("kind", Kind::OneOf(&["movie", "show"]), "Films or shows; required"),
        q("count", Kind::Number, "How many, 1 to 50"),
        q("feature", Kind::Text, "Only titles with this feature, such as genre:action"),
        q("seen", Kind::OneOf(&["1"]), "1 for what they watched too"),
        q("collections", Kind::OneOf(&["0"]), "0 for each film on its own, never a collection"),
        q("best", Kind::OneOf(&["1"]), "1 for the best matches in order, not a draw"),
    ]),
    ("/me/recommendations/blocks/preview", &[TARGET]),
    ("/me/recommendations/features", &[
        q("kind", Kind::OneOf(&["movie", "show"]), "Of films or of shows"),
        q("of", Kind::Text, "One kind of feature, such as genre"),
        WORDS,
    ]),
];
const TARGET: Field = q("target", Kind::Text, "A title (title:<id>) or a feature (genre:horror)");
const UPCOMING: [Field; 3] = [q("days", Kind::Number, "How far ahead, 1 to 90 days"), q("user_id", Kind::Text, "Whose shows count as followed"), q("mine", Kind::Flag, "Only what that person follows")];

/// A key as it is made and changed.
const KEY: &[Field] = &[
    must("name", Kind::Text, "Up to 60 characters"),
    must("permissions", Kind::Texts, "Such as activity:read; GET /keys/permissions lists them"),
    must("people", Kind::OneOf(&["me", "everyone"]), "Whose data it reads"),
    q("ip_allow", Kind::Texts, "Addresses and ranges it may be used from; none is from anywhere"),
    q("ip_deny", Kind::Texts, "Addresses and ranges it may not be used from"),
    q("starts_at", Kind::Number, "When it begins to work, in unix seconds"),
    q("expires_at", Kind::Number, "When it stops, in unix seconds; nothing is never"),
];
const IN_TRASH: &[Field] = &[must("deleted", Kind::Flag, "Into the trash, or back out of it")];
const PERMISSIONS: &[Field] = &[must("permissions", Kind::Texts, "The whole list, such as see_everyone")];
const FINDING: Field = must("key", Kind::Text, "The finding's own key");

/// What a write reads from its body, where that is an object whose parts can be named. A write that is left out reads none,
/// takes a file as it is (an import, a restore) or an object that depends on what it is about.
const BODIES: &[(&str, &str, &[Field])] = &[
    ("POST", "/auth/login", &[must("username", Kind::Text, "As in Jellyfin"), must("password", Kind::Text, "As in Jellyfin")]),
    ("PUT", "/activity/{id}", IN_TRASH),
    ("POST", "/me/seen", &[must("item_ids", Kind::Texts, "Episodes"), must("seen", Kind::Flag, "Seen, or not")]),
    ("PUT", "/me/appearance", &[must("finui_preset", Kind::Text, "A FinUI preset's code; empty for none")]),
    ("POST", "/keys", KEY),
    ("PUT", "/keys/{id}", KEY),
    ("POST", "/security/alerts/{id}/resolve", &[q("note", Kind::Text, "Why"), q("mute", Kind::Flag, "And none like it again")]),
    ("PUT", "/settings", &[]),
    ("PUT", "/tasks/{id}/triggers", &[must("triggers", Kind::Objects, "The task's whole schedule; an empty list is only by hand")]),
    ("PUT", "/permissions/defaults", PERMISSIONS),
    ("PUT", "/permissions/users/{id}", PERMISSIONS),
    ("POST", "/import/tautulli/run", &[must("wires", Kind::Objects, "Which Plex user is which Jellyfin user: plex_user_id and jellyfin_user_id")]),
    ("POST", "/import/tautulli/misplaced", &[must("trash", Kind::Flag, "Into the trash, or left as they are")]),
    ("POST", "/library/locate", &[must("from", Kind::Text, "The title the plays are on"), must("to", Kind::Text, "The title they belong to")]),
    ("POST", "/library/health/dismiss", &[FINDING, q("note", Kind::Text, "Why")]),
    ("POST", "/library/health/undismiss", &[FINDING]),
    ("PUT", "/backups/{name}", IN_TRASH),
    ("POST", "/me/recommendations/opened", &[must("item_id", Kind::Text, "The title they opened")]),
    ("PUT", "/me/recommendations/feedback/{item_id}", &[must("thumb", Kind::Number, "1 up, -1 down, 0 none"), q("rating", Kind::Number, "1 to 5; nothing is none")]),
    ("POST", "/me/recommendations/blocks", &[must("target", Kind::Text, "A title (title:<id>) or a feature (genre:horror)")]),
    ("PUT", "/me/recommendations/preferences", &[must("feature", Kind::Text, "Such as genre:drama"), must("level", Kind::Number, "2 love, 1 like, -1 dislike, -2 avoid, 0 forgets")]),
    ("PUT", "/me/recommendations/settings", &[q("randomness", Kind::Number, "0 to 100; nothing is the server's"), q("wildcard_pct", Kind::Number, "0 to 50; nothing is the server's")]),
    ("POST", "/plugin/home", &[q("seasons", Kind::Objects, "The seasons of the plugin's settings: key, title, genres, tags, watched, kinds")]),
];
/// Writes that take a file as it is.
const UPLOADS: [&str; 4] = ["/import/jellystat", "/import/streamystats", "/import/tautulli", "/backups/restore"];

fn schema(kind: Kind) -> Value {
    match kind {
        Kind::Text => json!({ "type": "string" }),
        Kind::Number => json!({ "type": "integer" }),
        Kind::Flag => json!({ "type": "boolean" }),
        Kind::Texts => json!({ "type": "array", "items": { "type": "string" } }),
        Kind::OneOf(list) => json!({ "type": "string", "enum": list }),
        Kind::Object => json!({ "type": "object" }),
        Kind::Objects => json!({ "type": "array", "items": schema(Kind::Object) }),
    }
}

fn body(r: &Route) -> Option<Value> {
    if r.method == "POST" && UPLOADS.contains(&r.path) {
        return Some(json!({ "required": true, "content": { "application/octet-stream": { "schema": { "type": "string", "format": "binary" } } } }));
    }
    let fields = BODIES.iter().find(|(m, p, _)| (*m, *p) == (r.method, r.path))?.2;
    let mut of = schema(Kind::Object);
    if !fields.is_empty() {
        of["properties"] = fields
            .iter()
            .map(|f| {
                let mut s = schema(f.kind);
                s["description"] = json!(f.what);
                (f.name.to_string(), s)
            })
            .collect::<Map<_, _>>()
            .into();
        of["required"] = json!(fields.iter().filter(|f| f.required).map(|f| f.name).collect::<Vec<_>>());
    }
    Some(json!({ "required": true, "content": { "application/json": { "schema": of } } }))
}

/// What a route takes from a key, as its description says it: one permission, or any of several.
fn permission(takes: Takes) -> Value {
    match takes {
        Takes::One(g, l) => json!(grants::name(g, l)),
        Takes::Either(groups) => json!(groups.iter().map(|g| grants::name(*g, Level::Read)).collect::<Vec<_>>()),
        Takes::AnyKey | Takes::Open | Takes::Session => Value::Null,
    }
}

fn operation(r: &Route) -> Value {
    let tag = match r.takes {
        Takes::One(g, _) => g.area().key(),
        Takes::Either(groups) => groups[0].area().key(),
        Takes::Open | Takes::AnyKey | Takes::Session => "general",
    };
    let mut params: Vec<Value> = r
        .path
        .split('/')
        .filter_map(|p| p.strip_prefix('{')?.strip_suffix('}'))
        .map(|name| json!({ "name": name, "in": "path", "required": true, "schema": { "type": "string" } }))
        .collect();
    let asked = QUERIES.iter().find(|(p, _)| *p == r.path).filter(|_| r.method == "GET").map_or(&[][..], |(_, f)| f);
    params.extend(asked.iter().map(|f| json!({ "name": f.name, "in": "query", "description": f.what, "schema": schema(f.kind) })));
    let mut answers = json!({ "200": { "description": "The answer" } });
    let mut op = json!({ "operationId": operation_id(r), "summary": r.what, "tags": [tag], "parameters": params });
    if r.takes != Takes::Open {
        answers["401"] = json!({ "$ref": "#/components/responses/NotSignedIn" });
        answers["403"] = json!({ "$ref": "#/components/responses/NotAllowed" });
        op["security"] = if r.takes == Takes::Session { json!([{ "session": [] }]) } else { json!([{ "key": [] }, { "session": [] }]) };
        op["x-finstats-permission"] = permission(r.takes);
    }
    op["responses"] = answers;
    if let Some(body) = body(r) {
        op["requestBody"] = body;
    }
    op
}

/// `get_users_id`: its method and path in one word, which no other route has.
fn operation_id(r: &Route) -> String {
    let path: String = r.path.trim_start_matches('/').chars().filter(|c| !matches!(c, '{' | '}')).map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    format!("{}_{path}", r.method.to_lowercase())
}

fn describe() -> Value {
    let mut paths: Map<String, Value> = Map::new();
    for r in ROUTES {
        let path = paths.entry(r.path).or_insert_with(|| json!({}));
        path[r.method.to_lowercase()] = operation(r);
    }
    let answer = |what: &str| json!({ "description": what, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } } });
    json!({
        "openapi": "3.1.0",
        "info": { "title": "FinStats", "version": env!("CARGO_PKG_VERSION"), "license": { "name": "GPL-3.0-only", "identifier": "GPL-3.0-only" } },
        "servers": [{ "url": "/api" }],
        "paths": paths,
        "components": {
            "securitySchemes": {
                "key": { "type": "http", "scheme": "bearer", "description": "An API key from Settings, API keys. What it opens is what it was given: see x-finstats-permission on each operation." },
                "session": { "type": "apiKey", "in": "cookie", "name": "finstats_session", "description": "A signed-in browser. An operation that takes nothing else is never opened by a key." },
            },
            "responses": {
                "NotSignedIn": answer("No credential, or one that no longer works"),
                "NotAllowed": answer("The key was not given the permission this takes, may not be used from this address, or its maker may not do this"),
            },
            "schemas": { "Error": { "type": "object", "properties": { "error": { "type": "string" } }, "required": ["error"] } },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeSet, HashMap};

    /// The fields of every struct a module's handlers read a request into, by its name, as a request writes them.
    fn fields_of(src: &str) -> HashMap<String, BTreeSet<String>> {
        let mut out = HashMap::new();
        for (at, _) in src.match_indices("struct ") {
            let Some((name, rest)) = src[at + 7..].split_once(" {\n") else { continue };
            if !name.chars().all(char::is_alphanumeric) {
                continue;
            }
            let body = &rest[..rest.find("\n}").unwrap_or(0)];
            let (mut fields, mut renamed) = (BTreeSet::new(), None);
            for line in body.lines().map(str::trim) {
                if let Some(to) = line.split_once("rename = \"").and_then(|(_, r)| r.split_once('"')) {
                    renamed = Some(to.0.to_string());
                } else if !line.starts_with(['/', '#'])
                    && let Some((field, _)) = line.split_once(": ")
                {
                    let field = field.rsplit(' ').next().unwrap().to_string();
                    fields.insert(renamed.take().unwrap_or(field));
                }
            }
            out.insert(name.to_string(), fields);
        }
        out
    }

    /// What the handler of a route reads, found where the router names it: `Query<X>` or `Json<X>` in its signature.
    fn read_by(method: &str, path: &str, wrapper: &str) -> Option<BTreeSet<String>> {
        let source = |module: &str| std::fs::read_to_string(format!("{}/src/{}.rs", env!("CARGO_MANIFEST_DIR"), module.replace("::", "/"))).unwrap();
        let api = source("api");
        let mut handler = None;
        for line in api.lines().filter(|l| l.trim().starts_with(&format!(".route(\"{path}\","))) {
            let call = format!("{}(", method.to_lowercase());
            for (i, _) in line.match_indices(&call).filter(|(i, _)| !line[..*i].ends_with(|c: char| c.is_alphanumeric() || c == '_')) {
                handler = Some(line[i + call.len()..].split(')').next().unwrap().trim_start_matches("crate::").to_string());
            }
        }
        let handler = handler?;
        let (module, name) = handler.rsplit_once("::").unwrap_or(("api", &handler));
        let src = source(module);
        let at = src.find(&format!("async fn {name}(")).unwrap_or_else(|| panic!("{handler}"));
        let signature = &src[at..at + src[at..].find('{').unwrap()];
        let of = signature.split(&format!("{wrapper}<")).nth(1)?.split('>').next()?;
        let (home, of) = of.trim_start_matches("crate::").rsplit_once("::").unwrap_or((module, of));
        // The common filters are stats' own, imported where they are used.
        fields_of(&source(home)).remove(of).or_else(|| fields_of(&source("stats")).remove(of))
    }

    /// What the description says a route reads is what its handler reads: no more, and nothing left out unsaid.
    #[test]
    fn it_names_what_the_handlers_read() {
        // Taken with the rest of a shared struct, and no use there: the id in the path is whose page it is.
        let unused = [("/users/{id}", "user_id"), ("/items/{id}", "library_id"), ("/libraries", "library_id"), ("/libraries/{id}", "library_id"), ("/stats/spans", "days"), ("/stats/spans", "from"), ("/stats/spans", "to"), ("/security", "library_id"), ("/img/user/{id}", "kind"), ("/img/arr/{service_id}/{media_id}", "kind")];
        for (path, fields) in QUERIES {
            assert!(grants::route("GET", path).is_some(), "{path}");
            let mut read = read_by("GET", path, "Query").unwrap_or_else(|| panic!("{path} reads nothing from its address"));
            read.retain(|f| !unused.contains(&(*path, f.as_str())));
            assert_eq!(fields.iter().map(|f| f.name.to_string()).collect::<BTreeSet<_>>(), read, "{path}");
        }
        for r in ROUTES.iter().filter(|r| r.method == "GET" && !r.path.starts_with("/public/")) {
            assert!(read_by("GET", r.path, "Query").is_none() || QUERIES.iter().any(|(p, _)| *p == r.path), "{} reads something the description does not say", r.path);
        }
        for (method, path, fields) in BODIES {
            assert!(grants::route(method, path).is_some(), "{method} {path}");
            let Some(read) = read_by(method, path, "Json") else {
                assert!(["/settings", "/tasks/{id}/triggers"].contains(path), "{method} {path}: its body is not an object with named parts");
                continue;
            };
            assert_eq!(fields.iter().map(|f| f.name.to_string()).collect::<BTreeSet<_>>(), read, "{method} {path}");
        }
    }

    /// A reader of OpenAPI holds a document to these: ids once each, every `$ref` there, every part of a path described.
    #[test]
    fn it_is_whole_and_holds_together() {
        let d = describe();
        assert_eq!((&d["openapi"], &d["info"]["version"]), (&json!("3.1.0"), &json!(env!("CARGO_PKG_VERSION"))));
        let mut ids = BTreeSet::new();
        for r in ROUTES {
            let op = &d["paths"][r.path][r.method.to_lowercase()];
            assert!(op["summary"].as_str().is_some_and(|s| !s.is_empty()) && op["responses"]["200"].is_object(), "{} {}", r.method, r.path);
            assert!(ids.insert(op["operationId"].as_str().unwrap().to_string()), "{} twice", op["operationId"]);
            let params = op["parameters"].as_array().unwrap();
            let named: BTreeSet<(&str, &str)> = params.iter().map(|p| (p["in"].as_str().unwrap(), p["name"].as_str().unwrap())).collect();
            assert_eq!(named.len(), params.len(), "{} says a parameter twice", r.path);
            assert_eq!(params.iter().filter(|p| p["in"] == "path").count(), r.path.matches('{').count());
            match r.takes {
                Takes::Open => assert!(op["security"].is_null() && op["responses"]["401"].is_null()),
                Takes::Session => assert_eq!(op["security"], json!([{ "session": [] }])),
                _ => assert!(op["security"].to_string().contains("key") && op["responses"]["403"].is_object()),
            }
        }
        assert_eq!(d["paths"]["/activity"]["get"]["x-finstats-permission"], "activity:read");
        assert_eq!(d["paths"]["/live"]["get"]["x-finstats-permission"], json!(["now_playing:read", "statistics:read", "downloads:read"]));
        assert_eq!(d["paths"].as_object().unwrap().values().map(|p| p.as_object().unwrap().len()).sum::<usize>(), ROUTES.len());
        fn refs(v: &Value, out: &mut Vec<String>) {
            match v {
                Value::Object(o) => o.iter().for_each(|(k, v)| if k == "$ref" { out.push(v.as_str().unwrap().to_string()) } else { refs(v, out) }),
                Value::Array(a) => a.iter().for_each(|v| refs(v, out)),
                _ => {}
            }
        }
        let mut found = vec![];
        refs(&d, &mut found);
        for r in found.iter().collect::<BTreeSet<_>>() {
            assert!(d.pointer(r.trim_start_matches('#')).is_some(), "{r}");
        }
    }
}
