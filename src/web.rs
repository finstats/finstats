//! The web UI's files, all of them in the binary: what is in `web/`, the script `ui/build.mjs` made of the pages, FinUI and
//! FinMotion (`assets/js/`) included, and the styles and looks FinUI's and FinMotion's packages hold (`Cargo.toml` names
//! the commit of each), under `/assets/finui/` and `/assets/finmotion/`.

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

/// A file by its path under `web/` (`assets/app.css`, `assets/finui/tokens.css`). A debug build reads it from disk, so an
/// edit shows on the next refresh: with a checkout of FinUI patched in (`CONTRIBUTING.md`), FinUI's too.
pub fn file(path: &str) -> Option<WebFile> {
    let packaged = |dir: &str, name: &str, held: Option<&'static [u8]>| {
        let held = held?;
        // Only a debug build looks on disk; a release build is never made to open a file it would not use.
        let now = if cfg!(debug_assertions) { std::fs::read(format!("{dir}/{name}")).ok() } else { None };
        let data = now.map_or(Cow::Borrowed(held), Cow::Owned);
        Some(WebFile { etag: etag(&data), data })
    };
    if let Some(name) = path.strip_prefix("assets/finui/") {
        return packaged(::finui::DIR, name, ::finui::file(name));
    }
    if let Some(name) = path.strip_prefix("assets/finmotion/") {
        return packaged(::finmotion::DIR, name, ::finmotion::file(name));
    }
    let f = WebAssets::get(path)?;
    Some(WebFile { etag: tag(&f.metadata.sha256_hash()), data: f.data })
}

/// How long a browser keeps a file (`Cache-Control`). A font never changes, and a chunk of the script has a hash of what is
/// in it in its name; everything else is asked about at every load, so a new version shows at once.
pub fn kept(path: &str) -> &'static str {
    if path.starts_with("assets/fonts/") || path.starts_with("assets/js/chunks/") { "public, max-age=31536000, immutable" } else { "no-cache" }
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

    /// A package serves its styles, its registry and (FinUI) its looks. The components are scripts of the pages' own by
    /// now, bundled into `assets/js/`: their source is nobody's to fetch.
    #[test]
    fn every_file_a_package_holds_is_served_and_nothing_else_of_theirs_is() {
        let packages = [("finui", ::finui::FILES, ::finui::DIR), ("finmotion", ::finmotion::FILES, ::finmotion::DIR)];
        for (name, files, dir) in packages {
            assert!(files.len() > 10, "{name} holds {} files", files.len());
            for (path, bytes) in files {
                assert!(path.ends_with(".css") || path.ends_with(".json"), "{name} serves {path}");
                let served = file(&format!("assets/{name}/{path}")).unwrap_or_else(|| panic!("{name}/{path}"));
                assert_eq!(&served.data[..], *bytes, "{name}/{path}");
                assert_eq!(served.etag, etag(bytes), "{name}/{path}");
            }
            let scripts: Vec<String> = crate::tsx::files(&std::path::Path::new(dir).join("lib")).into_iter().map(|f| format!("lib/{f}")).collect();
            assert!(!scripts.is_empty(), "{name} has no scripts in lib/");
            for path in ["", "README.md", "Cargo.toml", "rust/lib.rs", "../Cargo.toml", "components"].into_iter().chain(scripts.iter().map(String::as_str)) {
                assert!(file(&format!("assets/{name}/{path}")).is_none(), "{name}/{path} is served");
            }
            let copy = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web/assets").join(name);
            assert!(!copy.exists(), "a copy of {name} in web/: it comes from its package");
        }
    }

    /// Every file a page names is in the build, under the name the build gives it.
    #[test]
    fn every_file_the_pages_name_is_there() {
        for page in ["index.html", "public.html", "update.html"] {
            let html = text(page).unwrap();
            let named: Vec<&str> = ["src=\"/", "href=\"/"].iter().flat_map(|a| html.split(a).skip(1)).map(|rest| rest.split('"').next().unwrap()).collect();
            assert!(named.iter().any(|f| f.starts_with("assets/js/")), "{page} has no script: {named:?}");
            for path in named.into_iter().filter(|p| !["assets/finui.css", "assets/finmotion.css"].contains(p)) {
                assert!(file(path).is_some(), "{page} asks for /{path}, which is not in this build");
            }
        }
    }

    /// The script's chunks carry a hash of what is in them in their names, so a browser keeps them for good, as it does a
    /// font. Everything else has the same name in the next version and is asked about each time.
    #[test]
    fn only_what_its_name_says_the_content_of_is_kept_for_good() {
        let chunks: Vec<_> = WebAssets::iter().filter(|f| f.starts_with("assets/js/chunks/")).collect();
        assert!(chunks.len() > 5, "{chunks:?}");
        for chunk in &chunks {
            assert!(kept(chunk).contains("immutable"), "{chunk}");
            let hash = chunk.trim_end_matches(".js").rsplit('-').next().unwrap();
            assert!(hash.len() == 8 && hash.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()), "{chunk} has no hash in its name");
        }
        for asked in ["assets/js/main.js", "assets/js/public.js", "assets/js/theme.js", "assets/js/update.js", "assets/app.css", "assets/i18n/en-GB.json", "assets/finui/create/presets.json"] {
            assert!(file(asked).is_some(), "{asked} is not in this build");
            assert_eq!(kept(asked), "no-cache", "{asked}");
        }
    }

    /// What an API or a person says reaches the page as text, which React sees to. The ways round it are FinUI's icons, drawn
    /// from its own paths, and the layout's stylesheets, which `theme.ts` has to write before the first paint.
    #[test]
    fn no_page_makes_markup_of_a_text() {
        let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/src");
        let mut found = vec![];
        for (name, dir) in [("ui/src", ui), ("finui/components", std::path::Path::new(::finui::DIR).join("components")), ("finmotion/parts", std::path::Path::new(::finmotion::DIR).join("parts"))] {
            for f in crate::tsx::files(&dir) {
                let code = crate::tsx::read(&f, &std::fs::read_to_string(dir.join(&f)).unwrap()).code;
                let allowed: &[&str] = match f.as_str() {
                    "ui/icon.tsx" | "ui/animated-icon.tsx" => &["dangerouslySetInnerHTML"],
                    "theme.ts" => &["document.write"],
                    _ => &[],
                };
                for way in ["dangerouslySetInnerHTML", "innerHTML", "outerHTML", "insertAdjacentHTML", "createContextualFragment", "DOMParser", "document.write", "eval(", "new Function("] {
                    if code.contains(way) && !allowed.iter().any(|a| a.contains(way)) && !(way == "innerHTML" && !code.contains(".innerHTML")) {
                        found.push(format!("{name}/{f}: {way}"));
                    }
                }
            }
        }
        assert!(found.is_empty(), "markup made in a script:\n  {}", found.join("\n  "));
    }
}
