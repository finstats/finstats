//! Turning Jellyfin's session / media-stream JSON into the flat columns FinStats stores.
//! Shared by the live collector and the three importers (Jellystat, Streamystats, Tautulli) so all four produce
//! identical rows.

use serde_json::{Value, json};

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Streams {
    pub bitrate: Option<i64>,
    pub video_codec: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub video_range: Option<String>,
    pub bit_depth: Option<i64>,
    pub audio_codec: Option<String>,
    pub audio_channels: Option<i64>,
    pub audio_language: Option<String>,
    pub subtitle_codec: Option<String>,
    pub subtitle_language: Option<String>,
}

/// A text as Jellyfin, an import file or a backup gives it: trimmed, and nothing at all when it is empty or no text.
/// The collector, the library read and the importers all read their names and ids through this one.
pub fn opt_str(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|x| !x.is_empty()).map(str::to_string)
}

/// Accepts numbers and numeric strings (Jellystat stores bigints as strings).
pub fn int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(x) => x.trim().parse::<i64>().ok().or_else(|| x.trim().parse::<f64>().ok().map(|f| f as i64)),
        _ => None,
    }
}

/// The most bytes one file is taken to hold: a pebibyte, far past any disk. A bigger number (`"9e18"`, which `int`
/// saturates) is no size, since a few of them summed past what SQLite holds and broke every page that adds sizes up.
pub const SIZE_MAX: i64 = 1 << 50;

/// A file's size in bytes, from Jellyfin or an import: none when it is no number of bytes a disk could hold.
pub fn size(v: &Value) -> Option<i64> {
    int(v).filter(|n| (0..=SIZE_MAX).contains(n))
}

pub fn ticks_to_s(v: &Value) -> Option<i64> {
    int(v).map(|t| t / 10_000_000)
}

impl Streams {
    /// `media_streams` is a Jellyfin `MediaStreams` array; `play_state` selects the
    /// audio/subtitle track actually in use (falls back to the default track).
    pub fn extract(media_streams: &Value, play_state: &Value) -> Self {
        let mut out = Streams::default();
        let Some(streams) = media_streams.as_array() else { return out };
        let audio_idx = play_state["AudioStreamIndex"].as_i64();
        let sub_idx = play_state["SubtitleStreamIndex"].as_i64().filter(|i| *i >= 0);

        let of_type = |t: &'static str| streams.iter().filter(move |x| x["Type"].as_str() == Some(t));

        if let Some(v) = of_type("Video").next() {
            out.video_codec = opt_str(&v["Codec"]).map(|c| c.to_lowercase());
            out.width = int(&v["Width"]);
            out.height = int(&v["Height"]);
            out.bit_depth = int(&v["BitDepth"]);
            out.video_range = opt_str(&v["VideoRangeType"]).or_else(|| opt_str(&v["VideoRange"]));
        }
        let audio = audio_idx
            .and_then(|i| of_type("Audio").find(|a| a["Index"].as_i64() == Some(i)))
            .or_else(|| of_type("Audio").find(|a| a["IsDefault"].as_bool() == Some(true)))
            .or_else(|| of_type("Audio").next());
        if let Some(a) = audio {
            out.audio_codec = opt_str(&a["Codec"]).map(|c| c.to_lowercase());
            out.audio_channels = int(&a["Channels"]);
            out.audio_language = opt_str(&a["Language"]);
        }
        if let Some(sub) = sub_idx.and_then(|i| of_type("Subtitle").find(|x| x["Index"].as_i64() == Some(i))) {
            out.subtitle_codec = opt_str(&sub["Codec"]).map(|c| c.to_lowercase());
            out.subtitle_language = opt_str(&sub["Language"]).or(Some("und".into()));
        }
        let total = streams.iter().filter_map(|x| int(&x["BitRate"])).fold(0i64, |a, b| a.saturating_add(b.max(0)));
        out.bitrate = (total > 0).then_some(total);
        out
    }

    pub fn has_video(&self) -> bool {
        self.video_codec.is_some()
    }
}

/// The most genres a title keeps, and the longest name one has: well past what any catalogue gives.
const GENRES_MAX: usize = 32;
const GENRE_TEXT_MAX: usize = 100;

/// A title's genres (or the names of its studios) as they are kept, a JSON array of names: the first [`GENRES_MAX`] that are short texts. `None` when
/// there are none. They come from a server or somebody's file, and every page about genres unpacks every title's.
pub fn genres(v: &Value) -> Option<String> {
    let kept: Vec<&str> = v.as_array()?.iter().filter_map(Value::as_str).filter(|g| g.chars().count() <= GENRE_TEXT_MAX).take(GENRES_MAX).collect();
    (!kept.is_empty()).then(|| json!(kept).to_string())
}

/// The most tags one title keeps: TMDB gives a well described film forty or fifty.
const TAGS_MAX: usize = 80;

/// A title's tags as they are kept, a JSON array: the first [`TAGS_MAX`] short ones. `None` when there are none.
pub fn tags(v: &Value) -> Option<String> {
    let kept: Vec<&str> = v.as_array()?.iter().filter_map(Value::as_str).map(str::trim).filter(|g| !g.is_empty() && g.chars().count() <= GENRE_TEXT_MAX).take(TAGS_MAX).collect();
    (!kept.is_empty()).then(|| json!(kept).to_string())
}

/// The most languages one title's tracks are kept in: twice what the fullest disc has.
const LANGUAGES_MAX: usize = 64;

/// The languages of every track of one kind ("Audio", "Subtitle") as a JSON array, each once, in track
/// order: `["jpn","eng"]`, at most [`LANGUAGES_MAX`]. A track without a language counts as "und", because "there is a second audio
/// track, nobody knows in what" still answers "is there a dub?". `None` when there is no such track.
pub fn track_languages(media_streams: &Value, kind: &str) -> Option<String> {
    let codes = media_streams.as_array()?.iter().filter(|t| t["Type"].as_str() == Some(kind)).map(|t| {
        t["Language"].as_str().map(|l| l.trim().to_ascii_lowercase()).filter(|l| !l.is_empty() && l.len() <= 12 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).unwrap_or_else(|| "und".into())
    });
    let out = first_distinct(codes, LANGUAGES_MAX);
    (!out.is_empty()).then(|| serde_json::json!(out).to_string())
}

/// The first `most` different ones, in the order they come, **reading no further than the last one kept**: each is
/// compared with those kept so far, so the work is the list's length times `most` at the very worst, and what comes
/// after the last one kept costs nothing.
fn first_distinct(codes: impl Iterator<Item = String>, most: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for code in codes {
        if !out.contains(&code) {
            out.push(code);
            if out.len() >= most {
                break;
            }
        }
    }
    out
}

/// Languages as they arrive, each under the one code it is compared by: ISO 639-2/T, then every other spelling of it
/// (two letters, the bibliographic three, the parts of a macrolanguage tracks are tagged with, the name in English).
/// `cn` is TMDb's own for Cantonese.
const LANGUAGES: &[(&str, &[&str])] = &[
    ("afr", &["af", "afrikaans"]), ("amh", &["am", "amharic"]), ("ara", &["ar", "arabic"]), ("aze", &["az", "azerbaijani"]), ("bel", &["be", "belarusian"]),
    ("ben", &["bn", "bengali"]), ("bos", &["bs", "bosnian"]), ("bul", &["bg", "bulgarian"]), ("cat", &["ca", "catalan"]), ("ces", &["cs", "cze", "czech"]),
    ("cym", &["cy", "wel", "welsh"]), ("dan", &["da", "danish"]), ("deu", &["de", "ger", "german"]), ("ell", &["el", "gre", "greek"]), ("eng", &["en", "english"]),
    ("epo", &["eo", "esperanto"]), ("est", &["et", "estonian"]), ("eus", &["eu", "baq", "basque"]), ("fas", &["fa", "per", "persian"]), ("fil", &["tl", "tgl", "filipino", "tagalog"]),
    ("fin", &["fi", "finnish"]), ("fra", &["fr", "fre", "french"]), ("gle", &["ga", "irish"]), ("glg", &["gl", "galician"]), ("heb", &["he", "iw", "hebrew"]),
    ("hin", &["hi", "hindi"]), ("hrv", &["hr", "croatian"]), ("hun", &["hu", "hungarian"]), ("hye", &["hy", "arm", "armenian"]), ("ind", &["id", "indonesian"]),
    ("isl", &["is", "ice", "icelandic"]), ("ita", &["it", "italian"]), ("jpn", &["ja", "japanese"]), ("kan", &["kn", "kannada"]), ("kat", &["ka", "geo", "georgian"]),
    ("kaz", &["kk", "kazakh"]), ("khm", &["km", "khmer"]), ("kor", &["ko", "korean"]), ("kur", &["ku", "kurdish"]), ("lat", &["la", "latin"]),
    ("lav", &["lv", "latvian"]), ("lit", &["lt", "lithuanian"]), ("mal", &["ml", "malayalam"]), ("mar", &["mr", "marathi"]), ("mkd", &["mk", "mac", "macedonian"]),
    ("mon", &["mn", "mongolian"]), ("msa", &["ms", "may", "malay"]), ("mya", &["my", "bur", "burmese"]), ("nep", &["ne", "nepali"]), ("nld", &["nl", "dut", "dutch"]),
    ("nor", &["no", "nb", "nn", "nob", "nno", "norwegian"]), ("pan", &["pa", "punjabi"]), ("pol", &["pl", "polish"]), ("por", &["pt", "portuguese"]), ("ron", &["ro", "rum", "romanian"]),
    ("rus", &["ru", "russian"]), ("sin", &["si", "sinhala"]), ("slk", &["sk", "slo", "slovak"]), ("slv", &["sl", "slovenian"]), ("sme", &["se", "northern sami"]),
    ("spa", &["es", "spanish"]), ("sqi", &["sq", "alb", "albanian"]), ("srp", &["sr", "serbian"]), ("swa", &["sw", "swahili"]), ("swe", &["sv", "swedish"]),
    ("tam", &["ta", "tamil"]), ("tel", &["te", "telugu"]), ("tha", &["th", "thai"]), ("tur", &["tr", "turkish"]), ("ukr", &["uk", "ukrainian"]),
    ("urd", &["ur", "urdu"]), ("uzb", &["uz", "uzbek"]), ("vie", &["vi", "vietnamese"]), ("yid", &["yi", "yiddish"]), ("zho", &["zh", "cn", "chi", "cmn", "yue", "chinese", "mandarin", "cantonese"]),
    ("zul", &["zu", "zulu"]),
];

/// One code for a language however it was written, so a title's and a track's can be compared: `ja`, `jpn` and
/// `Japanese` are `jpn`; a region (`pt-BR`) is left off. A three-letter code the table lacks is itself; what names no
/// language (`und`), or none FinStats can read, is `None`.
pub fn language_code(raw: &str) -> Option<String> {
    let whole = raw.trim().to_ascii_lowercase();
    let code = whole.split(['-', '_']).next().unwrap_or_default();
    if matches!(code, "" | "und" | "unk" | "zxx" | "mis" | "mul") {
        return None;
    }
    if let Some((known, _)) = LANGUAGES.iter().find(|(known, others)| *known == code || others.contains(&code)) {
        return Some(known.to_string());
    }
    (code.len() == 3 && code.bytes().all(|b| b.is_ascii_lowercase())).then(|| code.to_string())
}

/// How many episodes can be played in each language, from each episode's `track_languages`: most episodes first,
/// then the language that comes earliest in any track list, then by code. One rule for the Languages card and for
/// Library health's dub check, so the two never disagree about a show.
pub fn language_counts<'a>(episodes: impl IntoIterator<Item = &'a [String]>) -> Vec<(String, i64)> {
    let mut seen: std::collections::HashMap<&'a str, (i64, usize)> = std::collections::HashMap::new();
    for languages in episodes {
        for (at, code) in languages.iter().enumerate() {
            let e = seen.entry(code.as_str()).or_insert((0, at));
            e.0 += 1;
            e.1 = e.1.min(at);
        }
    }
    let mut out: Vec<(&str, i64, usize)> = seen.into_iter().map(|(code, (n, at))| (code, n, at)).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)).then(a.0.cmp(b.0)));
    out.into_iter().map(|(code, n, _)| (code.to_string(), n)).collect()
}

/// The longest value a transcode keeps: longer than any codec, container or reason Jellyfin names.
const TRANSCODE_TEXT_MAX: usize = 64;
/// The most reasons a transcode keeps: more than Jellyfin has.
const TRANSCODE_REASONS_MAX: usize = 32;

/// Keep only the useful parts of Jellyfin's `TranscodingInfo`. It comes from a server or from somebody's import file and
/// is stored with the play, so it keeps only what a transcode can say: a short text, a number or a yes or no in each
/// place, and a few short reasons. A value of any other shape or length is not kept.
pub fn compact_transcode(t: &Value) -> Option<Value> {
    if !t.is_object() {
        return None;
    }
    let small = |v: &Value| match v {
        Value::String(x) if x.chars().count() <= TRANSCODE_TEXT_MAX => v.clone(),
        Value::Number(_) | Value::Bool(_) => v.clone(),
        _ => Value::Null,
    };
    Some(json!({
        "video_codec": small(&t["VideoCodec"]),
        "audio_codec": small(&t["AudioCodec"]),
        "container": small(&t["Container"]),
        "is_video_direct": t["IsVideoDirect"].as_bool().unwrap_or(false),
        "is_audio_direct": t["IsAudioDirect"].as_bool().unwrap_or(false),
        // "none" is Jellyfin saying it used no hardware, which is not the same as saying nothing (an older server).
        "hw_accel": opt_str(&small(&t["HardwareAccelerationType"])).map(|h| if h.eq_ignore_ascii_case("none") { "none".to_string() } else { h }),
        "reasons": normalize_reasons(&t["TranscodeReasons"]),
        "bitrate": small(&t["Bitrate"]),
        "width": small(&t["Width"]),
        "height": small(&t["Height"]),
        "audio_channels": small(&t["AudioChannels"]),
    }))
}

/// `TranscodeReasons` is an array on current servers and a comma separated string on old ones. A reason too long to be
/// one is left out, and only the first few are kept.
fn normalize_reasons(v: &Value) -> Vec<String> {
    let fits = |r: &&str| !r.is_empty() && r.chars().count() <= TRANSCODE_TEXT_MAX;
    match v {
        Value::Array(a) => a.iter().filter_map(|x| x.as_str()).filter(fits).take(TRANSCODE_REASONS_MAX).map(str::to_string).collect(),
        Value::String(x) => x.split(',').map(str::trim).filter(fits).take(TRANSCODE_REASONS_MAX).map(str::to_string).collect(),
        _ => vec![],
    }
}

/// Jellyfin reports "Transcode" for plain remuxes too; call those what they are.
pub fn effective_play_method(reported: Option<&str>, transcode: Option<&Value>) -> String {
    let reported = reported.unwrap_or("DirectPlay");
    if reported == "Transcode"
        && let Some(t) = transcode
        && t["is_video_direct"].as_bool() == Some(true)
        && t["is_audio_direct"].as_bool() == Some(true)
    {
        return "DirectStream".into();
    }
    reported.to_string()
}

pub fn resolution_label(width: Option<i64>, height: Option<i64>) -> Option<&'static str> {
    let (w, h) = (width.unwrap_or(0), height.unwrap_or(0));
    if w == 0 && h == 0 {
        return None;
    }
    // Width is the reliable dimension: scope films are 1920x800 but still "1080p".
    Some(if w >= 3800 || h >= 2000 {
        "4K"
    } else if w >= 2500 || h >= 1400 {
        "1440p"
    } else if w >= 1900 || h >= 1000 {
        "1080p"
    } else if w >= 1260 || h >= 700 {
        "720p"
    } else if w >= 1000 || h >= 560 {
        "576p"
    } else if w >= 700 || h >= 400 {
        "480p"
    } else {
        "SD"
    })
}

fn channels_label(ch: i64) -> String {
    match ch {
        1 => "1.0".into(),
        2 => "2.0".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        n => format!("{n}ch"),
    }
}

/// "HEVC 1080p HDR10"
pub fn video_label(codec: Option<&str>, width: Option<i64>, height: Option<i64>, range: Option<&str>) -> Option<String> {
    let codec = codec?;
    let mut out = codec.to_uppercase();
    if let Some(r) = resolution_label(width, height) {
        out.push(' ');
        out.push_str(r);
    }
    if let Some(r) = range.filter(|r| !r.is_empty()) {
        out.push(' ');
        out.push_str(r);
    }
    Some(out)
}

/// "EAC3 5.1 eng"
pub fn audio_label(codec: Option<&str>, channels: Option<i64>, language: Option<&str>) -> Option<String> {
    let codec = codec?;
    let mut out = codec.to_uppercase();
    if let Some(c) = channels.filter(|c| *c > 0) {
        out.push(' ');
        out.push_str(&channels_label(c));
    }
    if let Some(l) = language.filter(|l| !l.is_empty()) {
        out.push(' ');
        out.push_str(l);
    }
    Some(out)
}

pub fn subtitle_label(codec: Option<&str>, language: Option<&str>) -> Option<String> {
    let language = language?;
    Some(match codec {
        Some(c) => format!("{language} ({c})"),
        None => language.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A title's original language comes as TMDb writes it ("ja"), as TVDB does ("Spanish"), or as a tag; a track's comes
    /// in either of ISO 639-2's two spellings. Only one spelling of each can be compared.
    #[test]
    fn a_language_is_one_code_however_it_is_written() {
        for (raw, code) in [
            ("ja", "jpn"), ("jpn", "jpn"), ("Japanese", "jpn"), ("en", "eng"), ("en-US", "eng"), ("ENG", "eng"), (" Spanish ", "spa"), ("Greek", "ell"), ("gre", "ell"),
            ("fre", "fra"), ("fra", "fra"), ("ger", "deu"), ("no", "nor"), ("nb", "nor"), ("nno", "nor"), ("zh", "zho"), ("chi", "zho"), ("cn", "zho"), ("pt-BR", "por"),
            ("yor", "yor"),
        ] {
            assert_eq!(language_code(raw).as_deref(), Some(code), "{raw}");
        }
        for raw in ["", " ", "und", "unk", "zxx", "mul", "mis", "xx", "Sindarin", "Brazilian Sign", "q1x", "日本語"] {
            assert_eq!(language_code(raw), None, "{raw}");
        }
    }


    /// A file's size is a number of bytes a disk could hold: `"9e18"` read through `int` saturated, and two such sizes
    /// summed past what SQLite holds.
    #[test]
    fn a_size_no_disk_could_hold_is_no_size() {
        assert_eq!(size(&json!("1500000000")), Some(1_500_000_000));
        assert_eq!(size(&json!(1_500_000_000i64)), Some(1_500_000_000));
        for nonsense in [json!("9e18"), json!(9e18), json!(-5), json!("lots")] {
            assert_eq!(size(&nonsense), None, "{nonsense}");
        }
    }

    /// A stream's bitrate is the server's or an import file's to say: two claiming the most there can be are added up
    /// without a wrap or a panic, and a negative one adds nothing.
    #[test]
    fn bitrates_no_file_could_have_are_added_up_without_overflowing() {
        let streams = serde_json::json!([{ "Type": "Video", "BitRate": i64::MAX }, { "Type": "Audio", "BitRate": i64::MAX }, { "Type": "Audio", "BitRate": i64::MIN }]);
        assert_eq!(Streams::extract(&streams, &Value::Null).bitrate, Some(i64::MAX));
    }

    #[test]
    fn a_resolution_is_named_by_its_width_or_its_height() {
        for ((w, h), said) in [((3840, 1600), Some("4K")), ((0, 2160), Some("4K")), ((2560, 1440), Some("1440p")), ((1920, 800), Some("1080p")),
            ((1440, 1080), Some("1080p")), ((1280, 534), Some("720p")), ((1024, 576), Some("576p")), ((720, 576), Some("576p")), ((720, 480), Some("480p")),
            ((640, 360), Some("SD")), ((0, 0), None)] {
            assert_eq!(resolution_label(Some(w), Some(h)), said, "{w}x{h}");
        }
        assert_eq!(resolution_label(None, None), None);
        assert_eq!(resolution_label(Some(1920), None), Some("1080p"));
    }

    #[test]
    fn channels_are_named_as_a_layout() {
        for (ch, said) in [(1, "1.0"), (2, "2.0"), (6, "5.1"), (8, "7.1"), (3, "3ch"), (12, "12ch")] {
            assert_eq!(channels_label(ch), said);
        }
    }

    /// Languages by how many episodes have them, then by how early in the track list they come anywhere, then by code.
    #[test]
    fn language_counts_are_episodes_per_language() {
        let eps: Vec<Vec<String>> = [vec!["jpn", "eng", "fre"], vec!["jpn", "eng"], vec!["ger", "jpn"], vec!["dan"], vec![]]
            .into_iter()
            .map(|e| e.into_iter().map(String::from).collect())
            .collect();
        let got = language_counts(eps.iter().map(Vec::as_slice));
        let want: Vec<(String, i64)> = [("jpn", 3), ("eng", 2), ("dan", 1), ("ger", 1), ("fre", 1)].into_iter().map(|(c, n)| (c.into(), n)).collect();
        assert_eq!(got, want);
        assert!(language_counts(std::iter::empty()).is_empty());
    }

    #[test]
    fn picks_selected_tracks() {
        let streams = json!([
            {"Type": "Video", "Codec": "HEVC", "Width": 1920, "Height": 800, "VideoRangeType": "HDR10", "BitRate": 5000000, "Index": 0},
            {"Type": "Audio", "Codec": "aac", "Channels": 2, "Language": "eng", "IsDefault": true, "Index": 1, "BitRate": 128000},
            {"Type": "Audio", "Codec": "eac3", "Channels": 6, "Language": "jpn", "Index": 2},
            {"Type": "Subtitle", "Codec": "subrip", "Language": "eng", "Index": 3}
        ]);
        let st = Streams::extract(&streams, &json!({"AudioStreamIndex": 2, "SubtitleStreamIndex": 3}));
        assert_eq!(st.video_codec.as_deref(), Some("hevc"));
        assert_eq!(st.audio_codec.as_deref(), Some("eac3"));
        assert_eq!(st.audio_channels, Some(6));
        assert_eq!(st.subtitle_language.as_deref(), Some("eng"));
        assert_eq!(st.bitrate, Some(5128000));
        assert_eq!(resolution_label(st.width, st.height), Some("1080p"));

        let st = Streams::extract(&streams, &json!({"SubtitleStreamIndex": -1}));
        assert_eq!(st.audio_codec.as_deref(), Some("aac"));
        assert!(st.subtitle_language.is_none());
    }

    #[test]
    fn remux_is_direct_stream() {
        let t = compact_transcode(&json!({"IsVideoDirect": true, "IsAudioDirect": true, "TranscodeReasons": "ContainerNotSupported, AudioCodecNotSupported"})).unwrap();
        assert_eq!(effective_play_method(Some("Transcode"), Some(&t)), "DirectStream");
        assert_eq!(t["reasons"].as_array().unwrap().len(), 2);
        let t = compact_transcode(&json!({"IsVideoDirect": true, "IsAudioDirect": false})).unwrap();
        assert_eq!(effective_play_method(Some("Transcode"), Some(&t)), "Transcode");
    }

    /// A transcode is stored with every play and read back by every page about it, so what it keeps is bounded whatever a
    /// server or an import file sends: a value of the wrong shape or length is dropped, and only a few short reasons stay.
    #[test]
    fn a_transcode_keeps_only_short_values_and_a_few_short_reasons() {
        let reasons: Vec<String> = (0..100_000).map(|i| format!("Reason{i}")).collect();
        let t = compact_transcode(&json!({
            "VideoCodec": vec![0; 1000], "AudioCodec": "a".repeat(65), "Container": {"nested": [1, 2, 3]},
            "HardwareAccelerationType": "v".repeat(1000), "Bitrate": "9".repeat(1000), "Width": 1920, "Height": [1080],
            "AudioChannels": 6, "TranscodeReasons": reasons,
        }))
        .unwrap();
        for k in ["video_codec", "audio_codec", "container", "hw_accel", "bitrate", "height"] {
            assert_eq!(t[k], Value::Null, "{k}");
        }
        assert_eq!((t["width"].as_i64(), t["audio_channels"].as_i64()), (Some(1920), Some(6)));
        assert!(t["reasons"].as_array().unwrap().len() <= 32);
        assert!(t.to_string().len() < 2048, "{} bytes", t.to_string().len());
        let long = compact_transcode(&json!({ "TranscodeReasons": ["x".repeat(65), "VideoCodecNotSupported"] })).unwrap();
        assert_eq!(long["reasons"], json!(["VideoCodecNotSupported"]));
        let old = compact_transcode(&json!({ "TranscodeReasons": format!("{},AudioCodecNotSupported", "y".repeat(100_000)) })).unwrap();
        assert_eq!(old["reasons"], json!(["AudioCodecNotSupported"]));
        let kept = compact_transcode(&json!({ "VideoCodec": "hevc", "IsVideoDirect": true })).unwrap();
        assert_eq!((kept["video_codec"].as_str(), kept["is_video_direct"].as_bool()), (Some("hevc"), Some(true)));
    }

    #[test]
    fn numeric_strings() {
        assert_eq!(int(&json!("1497")), Some(1497));
        assert_eq!(ticks_to_s(&json!("14400000000")), Some(1440));
    }

    #[test]
    fn every_track_language_is_kept_once_and_in_order() {
        let streams = serde_json::json!([
            {"Type": "Video", "Language": "und"},
            {"Type": "Audio", "Language": "JPN"}, {"Type": "Audio", "Language": "eng"}, {"Type": "Audio", "Language": "eng"}, {"Type": "Audio"},
            {"Type": "Subtitle", "Language": "eng"}, {"Type": "Subtitle", "Language": "<script>"},
        ]);
        assert_eq!(track_languages(&streams, "Audio").as_deref(), Some(r#"["jpn","eng","und"]"#));
        assert_eq!(track_languages(&streams, "Subtitle").as_deref(), Some(r#"["eng","und"]"#));
        assert_eq!(track_languages(&serde_json::json!([{"Type": "Video"}]), "Audio"), None);
        assert_eq!(track_languages(&Value::Null, "Audio"), None);
    }

    /// Software is an answer Jellyfin gives ("none"); a server that says nothing has not said software. Capacity counts
    /// only the transcodes Jellyfin said either way about.
    #[test]
    fn a_transcode_keeps_whether_jellyfin_said_it_used_no_hardware() {
        let hw = |t: Value| compact_transcode(&t).unwrap()["hw_accel"].clone();
        assert_eq!(hw(json!({ "HardwareAccelerationType": "none" })), json!("none"));
        assert_eq!(hw(json!({ "HardwareAccelerationType": "None" })), json!("none"), "one spelling");
        assert_eq!(hw(json!({ "HardwareAccelerationType": "vaapi" })), json!("vaapi"));
        assert_eq!(hw(json!({ "VideoCodec": "h264" })), Value::Null, "not said");
        assert_eq!(hw(json!({ "HardwareAccelerationType": "" })), Value::Null);
    }

    /// The list comes from a server or somebody's file: two hundred thousand made-up languages on one title were compared
    /// with each other for minutes, inside an import's write lock.
    #[test]
    fn a_title_keeps_no_more_languages_than_any_disc_has() {
        let many: Vec<Value> = (0..100_000).map(|n| serde_json::json!({ "Type": "Audio", "Language": format!("{n:05}") })).collect();
        let kept: Vec<String> = serde_json::from_str(&track_languages(&Value::Array(many), "Audio").unwrap()).unwrap();
        assert_eq!((kept.len(), kept[0].as_str()), (64, "00000"), "the first ones, in track order");
        // Held by the tracks read, not by the clock: none after the last language kept, however many there are.
        let mut read = 0usize;
        let kept = first_distinct((0..100_000).map(|n| { read += 1; format!("{n:05}") }), LANGUAGES_MAX);
        assert_eq!((kept.len(), read), (LANGUAGES_MAX, LANGUAGES_MAX));
        // The same language a hundred thousand times is one, and each of them compared with that one only.
        let mut read = 0usize;
        assert_eq!(first_distinct((0..100_000).map(|_| { read += 1; "und".to_string() }), LANGUAGES_MAX), ["und"]);
        assert_eq!(read, 100_000);
    }

    /// Every page about genres unpacks every title's, so a title with two hundred thousand of them made one page take
    /// gigabytes. A title keeps a few short names, whoever says what it is.
    #[test]
    fn a_title_keeps_a_few_short_genres_and_nothing_else() {
        let many: Vec<String> = (0..1_000).map(|n| format!("Genre {n}")).collect();
        let kept: Vec<String> = serde_json::from_str(&genres(&serde_json::json!(many)).unwrap()).unwrap();
        assert_eq!((kept.len(), kept[0].as_str()), (32, "Genre 0"));
        assert_eq!(genres(&serde_json::json!(["Comedy", 7, null, ["Drama"], { "Name": "Crime" }, "x".repeat(101), "Sci-Fi & Fantasy"])).as_deref(), Some(r#"["Comedy","Sci-Fi & Fantasy"]"#));
        assert_eq!(genres(&serde_json::json!(["\u{e6}".repeat(100)])), Some(format!("[\"{}\"]", "\u{e6}".repeat(100))), "characters, not bytes");
        for none in [serde_json::json!([]), serde_json::json!([1]), Value::Null, serde_json::json!("Comedy")] {
            assert_eq!(genres(&none), None, "{none}");
        }
    }
}
