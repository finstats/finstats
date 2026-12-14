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

fn tag(hash: &[u8]) -> String {
    format!("\"{}\"", hex::encode(&hash[..8]))
}

/// A file by its path under `web/` (`assets/js/dom.js`, `assets/finui/core.js`). A debug build reads it from disk, so an
/// edit shows on the next refresh: with a checkout of FinUI patched in (`CONTRIBUTING.md`), FinUI's too.
pub fn file(path: &str) -> Option<WebFile> {
    let packaged = |dir: &str, name: &str, held: Option<&'static [u8]>| {
        let data = held.map(|bytes| match std::fs::read(format!("{dir}/{name}")) {
            Ok(now) if cfg!(debug_assertions) => Cow::Owned(now),
            _ => Cow::Borrowed(bytes),
        })?;
        Some(WebFile { etag: tag(&sha2::Sha256::digest(&data)), data })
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

/// A file that is text.
pub fn text(path: &str) -> anyhow::Result<String> {
    let f = file(path).ok_or_else(|| anyhow::anyhow!("{path} is not in this build"))?;
    Ok(String::from_utf8(f.data.into_owned())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_of_finui_and_finmotion_is_served_where_the_pages_import_it_and_nothing_else_of_theirs_is() {
        let packages = [("finui", ::finui::FILES), ("finmotion", ::finmotion::FILES)];
        for (name, files) in packages {
            assert!(files.len() > 20, "{name} holds {} files", files.len());
            for (path, bytes) in files {
                let served = file(&format!("assets/{name}/{path}")).unwrap_or_else(|| panic!("{name}/{path}"));
                assert_eq!(&served.data[..], *bytes, "{name}/{path}");
            }
            for path in ["", "README.md", "Cargo.toml", "rust/lib.rs", "../Cargo.toml", "components"] {
                assert!(file(&format!("assets/{name}/{path}")).is_none(), "{name}/{path} is served");
            }
            let copy = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web/assets").join(name);
            assert!(!copy.exists(), "a copy of {name} in web/: it comes from its package");
        }
    }
}
