//! FinMotion: how FinUI moves, put on top of it (`github.com/finstats/finmotion`). FinStats always wears it. Its scripts are
//! bundled into the pages (`ui/build.mjs`); its styles are held by its package (`web.rs`), and `/assets/finmotion.css` is
//! every stylesheet its registry lists, in order (the springs, then each part's), served as one, as `/assets/finui.css` is.
//! The tests below hold the registry to what FinMotion has.

use serde::Deserialize;

/// What `registry.json` says.
#[derive(Deserialize)]
#[allow(dead_code)]
pub struct Registry {
    pub name: String,
    pub license: String,
    pub prefix: String,
    /// What it moves: FinUI.
    pub on: String,
    /// The springs, moving from script, and what every part leans on.
    pub foundation: Vec<String>,
    pub parts: Vec<Part>,
    /// What it adds that FinUI has not (an odometer): its own components, after the parts.
    #[serde(default)]
    pub components: Vec<Part>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
pub struct Part {
    pub name: String,
    pub files: Vec<String>,
}

/// The registry, read through the embed.
pub fn registry() -> anyhow::Result<Registry> {
    Ok(serde_json::from_str(&crate::web::text("assets/finmotion/registry.json")?)?)
}

/// Every CSS file the registry lists (foundation, parts, components), each once, in order.
pub fn stylesheet() -> anyhow::Result<String> {
    let r = registry()?;
    crate::web::bundle("finmotion", "/* FinMotion: how FinUI moves, in registry.json's order. */", r.foundation.iter().chain(r.parts.iter().chain(r.components.iter()).flat_map(|p| p.files.iter())))
}

/// `/assets/finmotion.css`, with its ETag (`web::served`: put together once in a release build). The same for
/// everybody: a person's look is FinUI's preset, and FinMotion reads its pace from that.
pub fn served() -> anyhow::Result<crate::web::Styles> {
    static ONCE: std::sync::OnceLock<Result<crate::web::Styles, String>> = std::sync::OnceLock::new();
    crate::web::served(&ONCE, stylesheet)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    fn dir() -> PathBuf {
        PathBuf::from(::finmotion::DIR)
    }
    fn listed(r: &Registry) -> Vec<String> {
        r.foundation.iter().chain(r.parts.iter().chain(r.components.iter()).flat_map(|p| p.files.iter())).cloned().collect()
    }

    #[test]
    fn the_registry_is_finmotion_s_on_finui_and_carries_the_repository_s_licence() {
        let r = registry().unwrap();
        assert_eq!((r.name.as_str(), r.prefix.as_str(), r.on.as_str()), ("finmotion", "fm-", "finui"));
        let cargo = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
        assert!(cargo.contains(&format!("license = \"{}\"", r.license)), "FinMotion is under {}, FinStats under something else", r.license);
    }

    #[test]
    fn every_listed_file_exists_and_the_package_serves_every_stylesheet() {
        let listed = listed(&registry().unwrap());
        let missing: Vec<_> = listed.iter().filter(|f| !dir().join(f).is_file()).collect();
        assert!(missing.is_empty(), "listed in registry.json but not there: {missing:?}");
        let want: BTreeSet<String> = listed.into_iter().filter(|f| f.ends_with(".css")).chain(["registry.json".to_owned()]).collect();
        let held: BTreeSet<String> = ::finmotion::FILES.iter().map(|(p, _)| p.to_string()).collect();
        assert_eq!(held, want);
        let scripts: BTreeSet<String> = ["components", "lib", "parts"].iter().flat_map(|d| crate::tsx::files(&dir().join(d)).into_iter().map(move |f| format!("{d}/{f}"))).collect();
        let unlisted: Vec<_> = scripts.difference(&registry_files()).cloned().collect();
        assert!(unlisted.is_empty(), "in FinMotion but not in registry.json: {unlisted:?}");
    }
    fn registry_files() -> BTreeSet<String> {
        listed(&registry().unwrap()).into_iter().collect()
    }

    #[test]
    fn the_stylesheet_is_every_listed_css_file_once_and_in_order() {
        let r = registry().unwrap();
        let css = stylesheet().unwrap();
        let mut at = 0;
        for f in listed(&r).iter().filter(|f| f.ends_with(".css")) {
            let body = std::fs::read_to_string(dir().join(f)).unwrap();
            let found = css[at..].find(body.trim()).unwrap_or_else(|| panic!("{f} is not in the stylesheet, or not in order"));
            at += found + body.trim().len();
            assert_eq!(css.matches(body.trim()).count(), 1, "{f} is in it more than once");
        }
        assert!(css.contains("--spring-settle"), "the springs come with it");
    }
}
