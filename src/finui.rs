//! FinUI (`github.com/finstats/finui`), the component library the pages are built from. Its components are TypeScript, which
//! `ui/build.mjs` bundles into the pages from the package's folder; its styles and presets are held by the package
//! (`web.rs`), and FinStats serves the styles as one stylesheet, `/assets/finui.css`: the foundation (tokens, base) and
//! every component's CSS in `registry.json`'s order. The tests below hold the registry to what FinUI has.

use serde::Deserialize;

pub mod preset;

/// What `registry.json` says.
#[derive(Deserialize)]
#[allow(dead_code)]
pub struct Registry {
    pub name: String,
    pub license: String,
    pub prefix: String,
    /// The tokens, the base styles and what every component leans on (`lib/`), first.
    pub foundation: Vec<String>,
    pub components: Vec<Component>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
pub struct Component {
    pub name: String,
    pub category: String,
    pub files: Vec<String>,
    /// Every token its CSS reads.
    pub tokens: Vec<String>,
    /// Other FinUI components it is built from.
    pub requires: Vec<String>,
}

/// The registry, read through the embed.
pub fn registry() -> anyhow::Result<Registry> {
    Ok(serde_json::from_str(&crate::web::text("assets/finui/registry.json")?)?)
}

/// Every CSS file the registry lists, foundation first, each once, in order.
pub fn stylesheet() -> anyhow::Result<String> {
    let r = registry()?;
    crate::web::bundle("finui", "/* FinUI: the components of FinStats, in registry.json's order. */", r.foundation.iter().chain(r.components.iter().flat_map(|c| c.files.iter())))
}

/// `/assets/finui.css`, with its ETag (`web::served`: put together once in a release build).
pub fn served() -> anyhow::Result<crate::web::Styles> {
    static ONCE: std::sync::OnceLock<Result<crate::web::Styles, String>> = std::sync::OnceLock::new();
    crate::web::served(&ONCE, stylesheet)
}

/// `/assets/finui.css` as one person is sent it: the stylesheet as it ships, then what their preset sets, under an ETag
/// of the two together. The two are put together only when they are sent (`body`): a browser that already holds them
/// is answered from the tag alone, and the whole stylesheet was written out again for every such answer.
pub struct Worn {
    css: std::sync::Arc<String>,
    overlay: String,
    pub etag: String,
}

impl Worn {
    pub fn body(&self) -> String {
        [self.css.as_str(), self.overlay.as_str()].concat()
    }
}

/// `/assets/finui.css` wearing the preset set in Settings → Appearance. A code that names nothing (one stored before
/// an option was removed) is ignored rather than breaking every page.
pub fn served_with(preset: &str) -> anyhow::Result<Worn> {
    let (css, etag) = served()?;
    Ok(match preset::overlay(preset).filter(|o| !o.is_empty()) {
        Some(overlay) => Worn { css, overlay, etag: format!("{}-{preset}\"", etag.trim_end_matches('"')) },
        None => Worn { css, overlay: String::new(), etag },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tsx;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    fn web() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("web")
    }
    fn finui() -> PathBuf {
        PathBuf::from(::finui::DIR)
    }
    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }
    /// Every file under a folder, as paths relative to it.
    fn files_under(dir: &Path) -> Vec<String> {
        let mut out = vec![];
        let mut todo = vec![dir.to_path_buf()];
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    todo.push(p);
                } else {
                    out.push(p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        out.sort();
        out
    }
    /// Every file FinUI's package serves, by its path.
    fn held() -> Vec<String> {
        ::finui::FILES.iter().map(|(p, _)| p.to_string()).collect()
    }
    /// The TypeScript the pages are built from, with where it is: their own, FinUI's and FinMotion's.
    fn scripts() -> Vec<(String, PathBuf)> {
        let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/src");
        let (finui, finmotion) = (finui(), PathBuf::from(::finmotion::DIR));
        let folders = [("ui/src", ui), ("finui/components", finui.join("components")), ("finui/lib", finui.join("lib")),
            ("finmotion/components", finmotion.join("components")), ("finmotion/lib", finmotion.join("lib")), ("finmotion/parts", finmotion.join("parts"))];
        folders.iter().flat_map(|(name, dir)| tsx::files(dir).into_iter().map(move |f| (format!("{name}/{f}"), dir.join(&f)))).collect()
    }
    fn listed(r: &Registry) -> Vec<String> {
        r.foundation.iter().cloned().chain(r.components.iter().flat_map(|c| c.files.iter().cloned())).collect()
    }
    /// The CSS of a file without its comments, which may name a colour or a class in passing.
    fn uncommented(css: &str) -> String {
        let mut out = String::new();
        let mut rest = css;
        while let Some(at) = rest.find("/*") {
            out.push_str(&rest[..at]);
            rest = rest[at..].find("*/").map_or("", |end| &rest[at + end + 2..]);
        }
        out + rest
    }

    #[test]
    fn the_registry_is_finui_s_and_carries_the_repository_s_licence() {
        let r = registry().expect("finui/registry.json");
        assert_eq!((r.name.as_str(), r.prefix.as_str()), ("finui", "fui-"));
        let cargo = read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"));
        assert!(cargo.contains(&format!("license = \"{}\"", r.license)), "finui is under {}, FinStats under something else", r.license);
        let names: BTreeSet<&str> = r.components.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names.len(), r.components.len(), "a component is listed twice");
        for c in &r.components {
            for need in &c.requires {
                assert!(names.contains(need.as_str()), "{} requires {need}, which finui does not have", c.name);
            }
        }
    }

    /// Every file a component is made of is in the registry and there, and everything the package serves but the registry
    /// itself and the looks (`create/presets.json`, `p/<axis>/<option>.css`, held to FinUI's own by the QA stage `finui`)
    /// is a stylesheet it lists.
    #[test]
    fn every_listed_file_exists_and_every_file_is_listed() {
        let listed: BTreeSet<String> = listed(&registry().unwrap()).into_iter().collect();
        let there: BTreeSet<String> = ["components", "lib"].iter().flat_map(|dir| files_under(&finui().join(dir)).into_iter().map(move |f| format!("{dir}/{f}")))
            .chain(["tokens.css".to_string(), "base.css".to_string()]).collect();
        assert!(there.len() > 100, "FinUI has {} files", there.len());
        assert_eq!(listed.difference(&there).collect::<Vec<_>>(), [] as [&String; 0], "listed in registry.json but not there");
        assert_eq!(there.difference(&listed).collect::<Vec<_>>(), [] as [&String; 0], "in FinUI but not in registry.json");

        let served: BTreeSet<String> = held().into_iter().filter(|f| f != "registry.json" && !f.starts_with("p/") && !f.starts_with("create/")).collect();
        assert_eq!(served, listed.into_iter().filter(|f| f.ends_with(".css")).collect(), "the package serves FinUI's stylesheets and no script");
    }

    /// What one person is sent: the stylesheet as it ships under its own tag, or with their preset's tokens after it
    /// under a tag that names the preset too. A code that names nothing wears nothing.
    #[test]
    fn a_preset_is_worn_after_the_stylesheet_under_a_tag_of_its_own() {
        let (css, etag) = served().unwrap();
        for plain in ["", "0000", "zz"] {
            let worn = served_with(plain).unwrap();
            assert_eq!((worn.body().as_str(), &worn.etag), (css.as_str(), &etag), "{plain:?}");
        }
        let worn = served_with("0101").unwrap();
        assert_eq!(worn.body(), format!("{css}{}", preset::overlay("0101").unwrap()));
        let tag = worn.etag;
        assert_eq!(tag, format!("{}-0101\"", etag.trim_end_matches('"')));
        assert!(tag.starts_with('"') && tag.ends_with('"') && tag.matches('"').count() == 2, "{tag}");
    }

    #[test]
    fn the_stylesheet_is_every_listed_css_file_once_and_in_order() {
        let r = registry().unwrap();
        let css = stylesheet().unwrap();
        let mut at = 0;
        for f in listed(&r).iter().filter(|f| f.ends_with(".css")) {
            let body = read(&finui().join(f));
            let found = css[at..].find(body.trim()).unwrap_or_else(|| panic!("{f} is not in finui.css, or not after what comes before it"));
            at += found + body.trim().len();
            assert_eq!(css.matches(body.trim()).count(), 1, "{f} is in finui.css twice");
        }
        assert!(css.starts_with("/* FinUI"), "finui.css says what it is, by its name");
    }

    /// A component copied into any React project works there: it imports React and what is beside it in FinUI, nothing else.
    #[test]
    fn finui_imports_nothing_from_outside_finui() {
        let root = finui().canonicalize().unwrap();
        let mut checked = 0;
        for (file, path) in scripts().into_iter().filter(|(f, _)| f.starts_with("finui/")) {
            for from in imports(&file, &read(&path)) {
                checked += 1;
                if ["react", "react-dom", "react-dom/client"].contains(&from.as_str()) {
                    continue;
                }
                assert!(from.starts_with('.'), "{file} imports {from}: FinUI imports React and its own files only");
                let target = path.parent().unwrap().join(&from);
                let found = ["ts", "tsx"].iter().find_map(|x| PathBuf::from(format!("{}.{x}", target.display())).canonicalize().ok());
                let found = found.unwrap_or_else(|| panic!("{file} imports {from}, which is not there"));
                assert!(found.starts_with(&root), "{file} imports {from}: FinUI imports nothing from outside FinUI");
            }
        }
        assert!(checked > 100, "only {checked} imports were found");
    }

    /// The modules a file imports, types included.
    fn imports(file: &str, source: &str) -> Vec<String> {
        let code = tsx::read(file, source).code;
        let quoted = |after: &str| {
            let quote = after.chars().next().filter(|c| ['\'', '"'].contains(c))?;
            after[1..].split(quote).next().map(str::to_string)
        };
        ["from ", "import ", "import("].iter().flat_map(|word| code.match_indices(word).map(|(at, _)| &code[at + word.len()..])).filter_map(quoted).collect()
    }

    /// A colour is a token, and every token is `light-dark(light, dark)`, in `tokens.css` alone (and in a preset's tokens,
    /// `finui/p/`): a literal anywhere else is right in one theme and wrong in the other. Simple mode wears FinStats' own
    /// colours, so its token file is held to this too. The scripts are read as they are written, not as bundled.
    #[test]
    fn no_colour_literal_outside_the_tokens() {
        let assets = web().join("assets");
        let own = files_under(&assets).into_iter().filter(|f| !f.starts_with("js/")).map(|f| (f.clone(), assets.join(f)));
        let packaged = held().into_iter().filter(|f| f != "tokens.css" && !f.starts_with("p/")).map(|f| (format!("finui/{f}"), finui().join(f)));
        let moving = ::finmotion::FILES.iter().map(|(f, _)| (format!("finmotion/{f}"), Path::new(::finmotion::DIR).join(f)));
        let mut found = vec![];
        for (f, path) in own.chain(packaged).chain(moving).filter(|(f, _)| f.ends_with(".css")).chain(scripts()) {
            let text = read(&path);
            let code = if f.ends_with(".css") { uncommented(&text) } else { tsx::read(&f, &text).code };
            found.extend(colours(&f, &code));
        }
        assert!(found.is_empty(), "colours that are not tokens:\n{}", found.join("\n"));
    }

    /// The lines of a file's code that write a colour out.
    fn colours(f: &str, code: &str) -> Vec<String> {
        let written = |line: &str| {
            let hex = line.match_indices('#').any(|(i, _)| {
                let run: String = line[i + 1..].chars().take_while(char::is_ascii_hexdigit).collect();
                let next = line[i + 1 + run.len()..].chars().next();
                matches!(run.len(), 3 | 4 | 6 | 8) && !next.is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                    && (f.ends_with(".css") || line[..i].ends_with(['\'', '"', '`', ' ', ':']))
            });
            hex || ["rgb(", "rgba(", "hsl(", "hsla(", "light-dark("].iter().any(|k| line.contains(k))
        };
        code.lines().enumerate().filter(|(_, line)| written(line)).map(|(n, line)| format!("{f}:{}: {}", n + 1, line.trim())).collect()
    }

    #[test]
    fn a_colour_is_found_in_jsx_and_in_a_string_and_not_in_a_comment() {
        let source = "// #fff\nconst a = <rect fill=\"#a1b2c3\" style={{ color: 'rgb(1, 2, 3)' }} />;\n/* rgba(0,0,0,1)\n#000 */ const b = `#${id} #abc`;\nconst c = <a href=\"#add\">var(--text)</a>;\nconst d = '#section-fade';";
        let lines: Vec<String> = colours("a.tsx", &tsx::read("a.tsx", source).code).into_iter().map(|l| l.split(':').nth(1).unwrap().to_string()).collect();
        assert_eq!(lines, ["2", "4", "5"], "an address that could be a colour is taken for one");
    }

    /// A class `fui-x`, `fui-x--variant` or `fui-x__part` is styled by component x's CSS and nowhere else.
    #[test]
    fn a_finui_class_is_styled_by_its_own_component_only() {
        let r = registry().unwrap();
        let mut owner: BTreeMap<String, String> = BTreeMap::new();
        for c in &r.components {
            for f in c.files.iter().filter(|f| f.ends_with(".css")) {
                // Its own classes, and those of the components it says it is built with, as context (a flush card's
                // empty state, an empty state's button).
                for class in fui_classes(&uncommented(&read(&finui().join(f)))) {
                    let base = class.split("--").next().unwrap().split("__").next().unwrap().trim_start_matches("fui-").to_string();
                    assert!(base == c.name || c.requires.contains(&base), "{f} styles .{class}, which is neither {}'s nor of a component it requires", c.name);
                    owner.insert(class, c.name.clone());
                }
            }
        }
        // A page may place or adjust a component inside its own layout (`.health-tiles .fui-stat-tile__foot`), but a
        // selector made of FinUI's classes alone is a component's definition, and that lives in the component.
        // FinMotion is how FinUI moves, put on top of it: its parts style FinUI's classes on purpose (a column's foot to rise
        // from), and its own checker, in its QA, holds it to FinUI's classes and its own.
        for f in files_under(&web().join("assets")).iter().filter(|f| f.ends_with(".css")) {
            let css = uncommented(&read(&web().join("assets").join(f)));
            for selector in css.split('}').filter_map(|rule| rule.rsplit_once('{').map(|(sel, _)| sel.rsplit('{').next().unwrap_or(sel))) {
                for part in selector.split(',') {
                    let found = fui_classes(part);
                    let classes = part.matches('.').count();
                    assert!(found.is_empty() || classes > found.len(), "{f} defines {}: a FinUI class alone belongs in its component", part.trim());
                }
            }
        }
    }

    fn fui_classes(css: &str) -> BTreeSet<String> {
        css.match_indices(".fui-").map(|(i, _)| css[i + 1..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect()).collect()
    }

    #[test]
    fn every_token_a_component_reads_is_listed_and_defined() {
        let r = registry().unwrap();
        let tokens = uncommented(&read(&finui().join("tokens.css")));
        let defined: BTreeSet<String> = tokens.match_indices("--").filter(|(i, _)| tokens[i + 2..].split(':').next().is_some_and(|n| !n.contains([' ', ')', ',', ';']))).map(|(i, _)| tokens[i..].split(':').next().unwrap().to_string()).collect();
        for c in &r.components {
            let mut read_here = BTreeSet::new();
            let mut own = BTreeSet::new();
            for f in c.files.iter().filter(|f| f.ends_with(".css")) {
                let css = uncommented(&read(&finui().join(f)));
                read_here.extend(css.match_indices("var(--").map(|(i, _)| css[i + 4..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>()));
                // A component's own variables (the theme switch's --at, its stop): declared in its CSS, not tokens.
                own.extend(css.match_indices("--").filter(|(i, _)| *i == 0 || !css[..*i].ends_with('(')).map(|(i, _)| css[i..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>()).filter(|n| css.contains(&format!("{n}:"))));
            }
            let read_here: BTreeSet<String> = read_here.difference(&own).cloned().collect();
            let listed: BTreeSet<String> = c.tokens.iter().cloned().collect();
            assert_eq!(read_here, listed, "{}: the tokens its CSS reads and the tokens registry.json lists", c.name);
            for t in &listed {
                assert!(defined.contains(t), "{} reads {t}, which tokens.css does not define", c.name);
            }
        }
    }

    /// The server-drawn profile cards stay dark, and are drawn in the dark side of the same tokens the pages use.
    #[test]
    fn the_server_drawn_cards_are_the_dark_side_of_the_tokens() {
        let tokens = read(&finui().join("tokens.css"));
        let dark = |name: &str| -> String {
            let line = tokens.lines().find(|l| l.trim_start().starts_with(&format!("{name}:"))).unwrap_or_else(|| panic!("{name} is not a token"));
            let inner = line.split_once("light-dark(").unwrap_or_else(|| panic!("{name} is not light-dark()")).1;
            let mut depth = 0;
            let comma = inner.char_indices().find(|&(_, c)| { depth += (c == '(') as i32 - (c == ')') as i32; c == ',' && depth == 0 }).unwrap().0;
            inner[comma + 1..].split(')').next().unwrap().trim().to_lowercase()
        };
        use crate::card::*;
        let pairs = [("--bg", BG), ("--bg-2", TILE), ("--text", TEXT), ("--text-muted", MUTED), ("--text-faint", FAINT), ("--accent", ACCENT), ("--accent-hi", ACCENT_HI), ("--heat-0", HEAT_EMPTY)];
        for (token, card) in pairs.into_iter().chain(HEAT_RAMP.iter().enumerate().map(|(i, c)| (["--heat-1", "--heat-2", "--heat-3", "--heat-4", "--heat-5", "--heat-6"][i], *c))) {
            assert_eq!(dark(token), card.to_lowercase(), "card.rs and {token} must change together");
        }
    }

    /// A corner is a token (`--radius`, `--radius-sm`, `--radius-control`, `--radius-lg`, `--radius-pill`), so a
    /// preset can square or round every one of them. Only a circle (50%) and a hairline's 1–3 px are left as written.
    #[test]
    fn a_component_rounds_its_corners_with_a_token() {
        let r = registry().unwrap();
        let mut found = vec![];
        for f in r.components.iter().flat_map(|c| c.files.iter()).filter(|f| f.ends_with(".css")) {
            let css = uncommented(&read(&finui().join(f)));
            for (at, _) in css.match_indices("border-radius:") {
                let value = css[at + 14..].split([';', '}']).next().unwrap().trim();
                let tiny = value.strip_suffix("px").and_then(|n| n.parse::<f32>().ok()).is_some_and(|n| n < 4.0);
                if !(value.contains("var(--radius") || value == "50%" || value == "0" || tiny) {
                    found.push(format!("{f}: border-radius: {value}"));
                }
            }
        }
        assert!(found.is_empty(), "corners that are not tokens:\n{}", found.join("\n"));
    }
}
