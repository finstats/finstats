//! What a title is made of, for the purpose of liking it: its genres, studios, cast, directors, language, decade,
//! length, tags (TMDB's keywords, as Jellyfin keeps them) and franchise, each a feature with a weight from 0 to 1 within
//! the title. A feature is written `kind:value` (`genre:drama`,
//! `actor:<person id>`), which is how it is stored, filtered on and blocked.

use super::Domain;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Genre,
    Studio,
    Actor,
    Director,
    Language,
    Decade,
    Length,
    /// Jellyfin's tags, which are mostly TMDB's keywords ("time travel", "based on comic"), less the noise (`tags`).
    Tag,
    /// What a title is the next of: its Jellyfin collection, and its name less a number or a subtitle ("Iron Man 3" is
    /// "Iron Man"), so a sequel outside any collection is still known.
    Franchise,
}

impl Kind {
    pub const ALL: [Kind; 9] = [Kind::Genre, Kind::Studio, Kind::Actor, Kind::Director, Kind::Language, Kind::Decade, Kind::Length, Kind::Tag, Kind::Franchise];

    pub fn code(self) -> &'static str {
        match self {
            Kind::Genre => "genre",
            Kind::Studio => "studio",
            Kind::Actor => "actor",
            Kind::Director => "director",
            Kind::Language => "lang",
            Kind::Decade => "decade",
            Kind::Length => "length",
            Kind::Tag => "tag",
            Kind::Franchise => "franchise",
        }
    }

    /// The kind a stored feature is of.
    pub fn of(feature: &str) -> Option<Kind> {
        let (code, value) = feature.split_once(':')?;
        if value.is_empty() {
            return None;
        }
        Kind::ALL.into_iter().find(|k| k.code() == code)
    }

    pub fn index(self) -> usize {
        self as usize
    }

    /// Whether never watching it says something. Never choosing a genre, a decade or a length when the library is full
    /// of it is a mild no; never having seen an actor, a studio or a language says nothing about them.
    pub fn negative_lift(self) -> bool {
        matches!(self, Kind::Genre | Kind::Decade | Kind::Length)
    }
}

pub fn key(kind: Kind, value: &str) -> String {
    format!("{}:{}", kind.code(), value)
}

/// Genres as one vocabulary for films and shows: lower case, TV's joined genres split ("Action & Adventure" is action and
/// adventure, as a film would have it), and the usual spellings of one genre made one.
pub fn genres(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for g in raw {
        for part in g.split(" & ") {
            let p = part.trim().to_lowercase();
            let p = match p.as_str() {
                "sci-fi" | "scifi" | "science-fiction" | "sci fi" => "science fiction".to_string(),
                "kids" | "children" => "family".to_string(),
                "music" | "musical" => "music".to_string(),
                _ => p,
            };
            if !p.is_empty() && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// Tags that say nothing about whether a person would like a title: how it was made or sold, what is after the
/// credits, who it was for at the box office.
const NOISE: &[&str] = &[
    "duringcreditsstinger",
    "aftercreditsstinger",
    "post-credits scene",
    "mid-credits scene",
    "woman director",
    "3d",
    "imax",
    "remake",
    "sequel",
    "prequel",
    "spin off",
    "spin-off",
    "duplicate",
    "short film",
    "live action remake",
];

/// A title's tags as features: lower case, each once, without the noise (`NOISE`, a genre again, anything long or
/// numbered like a year). Which are common enough to count is the library's to say (`build::Library::new`).
pub fn tags(raw: &[String], title_genres: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for t in raw {
        let t = t.trim().to_lowercase();
        let words = t.split_whitespace().count();
        if t.chars().count() < 3 || words > 5 || NOISE.contains(&t.as_str()) || title_genres.contains(&t) || t.chars().all(|c| c.is_ascii_digit() || c.is_whitespace()) {
            continue;
        }
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// A title's name as a franchise: `(key, label)`, its name before a subtitle and without a number at its end ("Iron Man
/// 3" and "Iron Man" are "iron man"; "Star Trek: Discovery" is "star trek"; "Jackass 3.5" is "jackass"). Only a franchise
/// two titles share counts (`build::Library::new`), so a name of its own is harmless.
pub fn franchise(name: &str) -> Option<(String, String)> {
    let head = name.split(':').next().unwrap_or(name);
    let head = head.split(" - ").next().unwrap_or(head);
    let mut words: Vec<&str> = head.split_whitespace().collect();
    let numbered = |w: &str| {
        let bare: String = w.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        bare.is_empty()
            || bare.chars().all(|c| c.is_ascii_digit())
            || matches!(bare.as_str(), "ii" | "iii" | "iv" | "v" | "vi" | "vii" | "viii" | "ix" | "x" | "part" | "chapter" | "vol" | "volume" | "3d" | "returns" | "reloaded")
            || (bare.ends_with('d') && bare.len() <= 3 && bare[..bare.len() - 1].chars().all(|c| c.is_ascii_digit()))
    };
    while words.len() > 1 && words.last().is_some_and(|w| numbered(w)) {
        words.pop();
    }
    let label = words.join(" ");
    let key: Vec<String> = words
        .iter()
        .map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    let key: Vec<&str> = key.iter().map(String::as_str).skip_while(|w| matches!(*w, "the" | "a" | "an")).collect();
    if key.is_empty() || key.iter().all(|w| w.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    Some((key.join(" "), label))
}

pub fn decade(year: Option<i64>) -> Option<String> {
    year.filter(|y| (1870..=2200).contains(y)).map(|y| (y / 10 * 10).to_string())
}

/// A film's length, or a show's usual episode length, as a bucket. Films and episodes have their own buckets.
pub fn length(domain: Domain, runtime_s: Option<i64>) -> Option<String> {
    let m = runtime_s.filter(|s| *s > 0)? / 60;
    Some(match domain {
        Domain::Movie => match m {
            ..90 => "film-under-90",
            90..110 => "film-90-110",
            110..130 => "film-110-130",
            130..150 => "film-130-150",
            _ => "film-150-plus",
        },
        Domain::Show => match m {
            ..25 => "episode-under-25",
            25..35 => "episode-25-35",
            35..50 => "episode-35-50",
            50..70 => "episode-50-70",
            _ => "episode-70-plus",
        },
    }
    .to_string())
}

/// How much a credited actor weighs, by their place in the billing (0 first). A film's lead counts fully and the tenth
/// name little. A show's cast is its recurring cast, so it falls off more slowly.
pub fn billing_weight(domain: Domain, rank: usize) -> Option<f32> {
    match domain {
        Domain::Movie => (rank < 10).then(|| (1.0 - 0.2 * rank as f32).max(0.1)),
        Domain::Show => (rank < 12).then(|| (1.0 - 0.1 * rank as f32).max(0.3)),
    }
}

/// A title as the library describes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Described {
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub language: Option<String>,
    pub year: Option<i64>,
    /// A film's runtime; a show's usual episode runtime.
    pub runtime_s: Option<i64>,
    /// (Actor or Director, person id, name, billing order).
    pub people: Vec<(String, String, String, i64)>,
    /// Its name, for its franchise.
    pub name: String,
    pub tags: Vec<String>,
    /// The Jellyfin collections it is in: (id, name).
    pub collections: Vec<(String, String)>,
}

/// One feature of a title: its key, what a person reads for it, and its weight in the title.
#[derive(Debug, Clone, PartialEq)]
pub struct Feature {
    pub key: String,
    pub label: String,
    pub weight: f32,
}

pub fn features(domain: Domain, d: &Described) -> Vec<Feature> {
    let mut out: Vec<Feature> = vec![];
    let mut push = |kind: Kind, value: &str, label: &str, weight: f32| {
        let k = key(kind, value);
        if !out.iter().any(|f| f.key == k) {
            out.push(Feature { key: k, label: label.to_string(), weight });
        }
    };
    let raw_by_canonical: Vec<(String, String)> = d.genres.iter().flat_map(|g| genres(std::slice::from_ref(g)).into_iter().map(move |c| (c, g.clone()))).collect();
    for g in genres(&d.genres) {
        let label = raw_by_canonical.iter().find(|(c, raw)| *c == g && !raw.contains(" & ")).map(|(_, raw)| raw.clone()).unwrap_or_else(|| capitalise(&g));
        push(Kind::Genre, &g, &label, 1.0);
    }
    for s in &d.studios {
        let s = s.trim();
        if !s.is_empty() {
            push(Kind::Studio, &s.to_lowercase(), s, 1.0);
        }
    }
    if let Some(l) = d.language.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
        push(Kind::Language, &l.to_lowercase(), l, 1.0);
    }
    if let Some(dec) = decade(d.year) {
        push(Kind::Decade, &dec, &format!("{dec}s"), 1.0);
    }
    if let Some(len) = length(domain, d.runtime_s) {
        push(Kind::Length, &len, &len, 1.0);
    }
    for t in tags(&d.tags, &genres(&d.genres)) {
        push(Kind::Tag, &t, &capitalise(&t), 1.0);
    }
    for (id, name) in &d.collections {
        push(Kind::Franchise, &format!("set:{id}"), name, 1.0);
    }
    if let Some((key, label)) = franchise(&d.name) {
        push(Kind::Franchise, &format!("name:{key}"), &label, 1.0);
    }
    let mut people = d.people.clone();
    people.sort_by_key(|p| p.3);
    let mut actors = 0usize;
    for (kind, id, name, _) in &people {
        match kind.as_str() {
            "Actor" => {
                if let Some(w) = billing_weight(domain, actors) {
                    push(Kind::Actor, id, name, w);
                }
                actors += 1;
            }
            "Director" => push(Kind::Director, id, name, 1.0),
            _ => {}
        }
    }
    out
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn tv_genres_and_film_genres_are_one_vocabulary() {
        assert_eq!(genres(&s(&["Action & Adventure", "Sci-Fi & Fantasy"])), s(&["action", "adventure", "science fiction", "fantasy"]));
        assert_eq!(genres(&s(&["Science Fiction", "Action", "action"])), s(&["science fiction", "action"]));
    }

    #[test]
    fn a_feature_says_its_kind() {
        assert_eq!(Kind::of("genre:horror"), Some(Kind::Genre));
        assert_eq!(Kind::of("actor:abc"), Some(Kind::Actor));
        assert_eq!(Kind::of("genre:"), None);
        assert_eq!(Kind::of("nonsense"), None);
        assert_eq!(Kind::of("weather:rain"), None);
    }

    #[test]
    fn films_and_episodes_have_their_own_length_buckets() {
        assert_eq!(length(Domain::Movie, Some(100 * 60)).as_deref(), Some("film-90-110"));
        assert_eq!(length(Domain::Show, Some(42 * 60)).as_deref(), Some("episode-35-50"));
        assert_eq!(length(Domain::Movie, Some(0)), None);
        assert_eq!(decade(Some(1957)).as_deref(), Some("1950"));
        assert_eq!(decade(Some(0)), None);
    }

    #[test]
    fn a_lead_counts_more_than_the_tenth_name_and_a_show_falls_off_slower() {
        assert_eq!(billing_weight(Domain::Movie, 0), Some(1.0));
        assert!(billing_weight(Domain::Movie, 4).unwrap() < billing_weight(Domain::Show, 4).unwrap());
        assert_eq!(billing_weight(Domain::Movie, 10), None);
    }

    #[test]
    fn a_title_becomes_weighted_features() {
        let d = Described {
            genres: s(&["Science Fiction", "Action & Adventure"]),
            studios: s(&["Blender Studio"]),
            language: Some("eng".into()),
            year: Some(2008),
            runtime_s: Some(95 * 60),
            people: vec![
                ("Actor".into(), "p2".into(), "Second".into(), 1),
                ("Actor".into(), "p1".into(), "Lead".into(), 0),
                ("Director".into(), "d1".into(), "Director One".into(), 0),
            ],
            name: "Big Buck Bunny 2".into(),
            tags: s(&["duringcreditsstinger", "Rabbit", "rabbit", "Science Fiction", "2008"]),
            collections: vec![("bb".into(), "Bunny Collection".into())],
        };
        let f = features(Domain::Movie, &d);
        let get = |k: &str| f.iter().find(|x| x.key == k).unwrap_or_else(|| panic!("{k} in {f:?}"));
        assert_eq!(get("genre:science fiction").label, "Science Fiction");
        assert_eq!(get("genre:action").label, "Action");
        assert_eq!(get("studio:blender studio").label, "Blender Studio");
        assert_eq!(get("actor:p1").weight, 1.0);
        assert!(get("actor:p2").weight < 1.0);
        assert_eq!(get("director:d1").label, "Director One");
        assert_eq!(get("decade:2000").label, "2000s");
        assert_eq!(get("lang:eng").weight, 1.0);
        assert!(f.iter().any(|x| x.key == "length:film-90-110"));
        assert_eq!(get("tag:rabbit").label, "Rabbit");
        assert_eq!(f.iter().filter(|x| x.key.starts_with("tag:")).count(), 1, "the stinger, the genre again and the year are noise: {f:?}");
        assert_eq!(get("franchise:set:bb").label, "Bunny Collection");
        assert_eq!(get("franchise:name:big buck bunny").label, "Big Buck Bunny");
    }

    #[test]
    fn a_sequel_is_known_by_its_name() {
        let key = |n: &str| franchise(n).map(|f| f.0);
        assert_eq!(key("Iron Man 3"), key("Iron Man"));
        assert_eq!(key("Iron Man 2").as_deref(), Some("iron man"));
        assert_eq!(key("Jackass 3.5"), key("Jackass 3D"));
        assert_eq!(key("Jackass 3D").as_deref(), Some("jackass"));
        assert_eq!(key("Star Trek: Discovery"), key("Star Trek: Picard"));
        assert_eq!(key("Mission: Impossible - Fallout"), key("Mission: Impossible"));
        assert_eq!(key("Rocky IV"), key("Rocky"));
        assert_eq!(key("The Hobbit: An Unexpected Journey").as_deref(), Some("hobbit"));
        assert_ne!(key("The Green Mile"), key("The Hangover"));
        assert_eq!(franchise("Iron Man 3").unwrap().1, "Iron Man");
        assert_eq!(key("1917"), None, "a number alone is no franchise");
        assert_eq!(key("2012"), None);
    }
}
