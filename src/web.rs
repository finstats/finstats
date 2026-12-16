//! The web UI's files, all of them in the binary: FinStats' own from `web/`, FinUI's and FinMotion's from their packages
//! (`Cargo.toml` names the commit of each), under `/assets/finui/` and `/assets/finmotion/` as the pages import them.

use rust_embed::RustEmbed;
use sha2::Digest;
use std::borrow::Cow;

#[derive(RustEmbed)]
#[folder = "$CARGO_MANIFEST_DIR/web"]
pub struct WebAssets;

/// A file and the tag a browser asks about it by.
pub struct WebFile {
    pub data: Cow<'static, [u8]>,
    pub etag: String,
}

/// The tag for a SHA-256: its first eight bytes, in hex, in quotes.
fn tag(hash: &[u8]) -> String {
    format!("\"{}\"", hex::encode(&hash[..8]))
}

/// The tag a browser asks about these bytes by: every file's and every bundled stylesheet's is made here.
pub fn etag(bytes: &[u8]) -> String {
    tag(&sha2::Sha256::digest(bytes))
}

/// The CSS files among `paths` (each under `assets/<dir>/`) as one stylesheet: `header`, then each file once, in order.
pub fn bundle<'a>(dir: &str, header: &str, paths: impl Iterator<Item = &'a String>) -> anyhow::Result<String> {
    let mut out = format!("{header}\n");
    for path in paths.filter(|p| p.ends_with(".css")) {
        out.push('\n');
        out.push_str(text(&format!("assets/{dir}/{path}"))?.trim());
        out.push('\n');
    }
    Ok(out)
}

/// A bundled stylesheet and its ETag.
pub type Styles = (std::sync::Arc<String>, String);

fn tagged(css: String) -> Styles {
    let etag = etag(css.as_bytes());
    (std::sync::Arc::new(css), etag)
}

/// A bundled stylesheet as it is served (`/assets/finui.css`, `/assets/finmotion.css`). A release build puts it together
/// once (`once`); a debug build reads the files again on every request, so an edit shows on the next refresh as it does
/// for every other file.
pub fn served(kept: &'static std::sync::OnceLock<Result<Styles, String>>, stylesheet: fn() -> anyhow::Result<String>) -> anyhow::Result<Styles> {
    if cfg!(debug_assertions) {
        return stylesheet().map(tagged);
    }
    once(kept, stylesheet)
}

/// The stylesheet put together once and kept, or why it could not be, which is then the answer every time: kept as an
/// empty stylesheet, it was sent as if it were whole.
fn once(kept: &'static std::sync::OnceLock<Result<Styles, String>>, stylesheet: fn() -> anyhow::Result<String>) -> anyhow::Result<Styles> {
    kept.get_or_init(|| stylesheet().map(tagged).map_err(|e| format!("{e:#}"))).clone().map_err(|why| anyhow::anyhow!(why))
}

/// A package's files as the build holds them (`finui::FILES`), and the tag of each.
type Packaged = &'static [(&'static str, &'static [u8])];
type Tags = std::sync::OnceLock<std::collections::HashMap<&'static str, String>>;

/// The tag of a packaged file as the build holds it, worked out once for the whole package: a browser asks about every
/// module of FinUI and FinMotion at each page load, and answering "not modified" cost a SHA-256 of the file each time.
fn held_tag(tags: &'static Tags, files: Packaged, name: &str) -> Option<&'static str> {
    tags.get_or_init(|| files.iter().map(|(path, bytes)| (*path, etag(bytes))).collect()).get(name).map(String::as_str)
}

fn finui_tag(name: &str) -> Option<&'static str> {
    static TAGS: Tags = Tags::new();
    held_tag(&TAGS, ::finui::FILES, name)
}

fn finmotion_tag(name: &str) -> Option<&'static str> {
    static TAGS: Tags = Tags::new();
    held_tag(&TAGS, ::finmotion::FILES, name)
}

/// A file by its path under `web/` (`assets/js/dom.js`, `assets/finui/core.js`). A debug build reads it from disk, so an
/// edit shows on the next refresh: with a checkout of FinUI patched in (`CONTRIBUTING.md`), FinUI's too.
pub fn file(path: &str) -> Option<WebFile> {
    let packaged = |dir: &str, name: &str, held: Option<&'static [u8]>, tag: fn(&str) -> Option<&'static str>| {
        let held = held?;
        // Only a debug build looks on disk; a release build is never made to open a file it would not use.
        if cfg!(debug_assertions)
            && let Ok(now) = std::fs::read(format!("{dir}/{name}"))
        {
            return Some(WebFile { etag: etag(&now), data: Cow::Owned(now) });
        }
        Some(WebFile { etag: tag(name)?.to_string(), data: Cow::Borrowed(held) })
    };
    if let Some(name) = path.strip_prefix("assets/finui/") {
        return packaged(::finui::DIR, name, ::finui::file(name), finui_tag);
    }
    if let Some(name) = path.strip_prefix("assets/finmotion/") {
        return packaged(::finmotion::DIR, name, ::finmotion::file(name), finmotion_tag);
    }
    let f = WebAssets::get(path)?;
    Some(WebFile { etag: tag(&f.metadata.sha256_hash()), data: f.data })
}

/// A file that is text.
pub fn text(path: &str) -> anyhow::Result<String> {
    let f = file(path).ok_or_else(|| anyhow::anyhow!("{path} is not in this build"))?;
    Ok(String::from_utf8(f.data.into_owned())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stylesheet is put together once and handed out as it stands. One that cannot be (a file its registry names is
    /// not in the build) is an error every time it is asked for: kept as an empty stylesheet, it was sent as if it were
    /// whole, every page unstyled and not a word in the log.
    #[test]
    fn a_stylesheet_is_put_together_once_and_one_that_cannot_be_is_an_error_each_time() {
        static TRIED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        static BROKEN: std::sync::OnceLock<Result<Styles, String>> = std::sync::OnceLock::new();
        fn broken() -> anyhow::Result<String> {
            TRIED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            anyhow::bail!("components/button/button.css is not in this build")
        }
        for _ in 0..2 {
            let why = once(&BROKEN, broken).expect_err("a stylesheet that could not be put together was served");
            assert!(why.to_string().contains("button.css"), "{why}");
        }
        assert_eq!(TRIED.load(std::sync::atomic::Ordering::SeqCst), 1, "and it is not tried again at every request");

        static WHOLE: std::sync::OnceLock<Result<Styles, String>> = std::sync::OnceLock::new();
        let (first, again) = (once(&WHOLE, || Ok("a { color: red }".into())).unwrap(), once(&WHOLE, || Ok("b {}".into())).unwrap());
        assert!(std::sync::Arc::ptr_eq(&first.0, &again.0), "it is put together once, not per request");
        assert_eq!((first.0.as_str(), first.1.as_str()), ("a { color: red }", etag(b"a { color: red }").as_str()));
    }

    /// A browser asks about every module at each page load, and each answer hashed the file again. The files a build
    /// holds never change while it runs: each is hashed once.
    #[test]
    fn a_packaged_file_is_hashed_once() {
        type TagOf = fn(&str) -> Option<&'static str>;
        let packages: [(Packaged, TagOf); 2] = [(::finui::FILES, finui_tag), (::finmotion::FILES, finmotion_tag)];
        for (files, tag_of) in packages {
            let (name, bytes) = files[0];
            let (first, again) = (tag_of(name).unwrap(), tag_of(name).unwrap());
            assert!(std::ptr::eq(first, again), "{name} was hashed again");
            assert_eq!(first, etag(bytes), "{name}");
            assert_eq!(tag_of("README.md"), None, "a file the package does not hold has no tag");
        }
    }

    #[test]
    fn every_file_of_finui_and_finmotion_is_served_where_the_pages_import_it_and_nothing_else_of_theirs_is() {
        let packages = [("finui", ::finui::FILES), ("finmotion", ::finmotion::FILES)];
        for (name, files) in packages {
            assert!(files.len() > 20, "{name} holds {} files", files.len());
            for (path, bytes) in files {
                let served = file(&format!("assets/{name}/{path}")).unwrap_or_else(|| panic!("{name}/{path}"));
                assert_eq!(&served.data[..], *bytes, "{name}/{path}");
                assert_eq!(served.etag, etag(bytes), "{name}/{path}");
            }
            for path in ["", "README.md", "Cargo.toml", "rust/lib.rs", "../Cargo.toml", "components"] {
                assert!(file(&format!("assets/{name}/{path}")).is_none(), "{name}/{path} is served");
            }
            let copy = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web/assets").join(name);
            assert!(!copy.exists(), "a copy of {name} in web/: it comes from its package");
        }
    }
}
