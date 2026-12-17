//! Refuses to build FinStats without its web UI: the script the pages run is made first, from `ui/`, and is in no commit.

fn main() {
    println!("cargo::rerun-if-changed=web/assets/js");
    if !std::path::Path::new("web/assets/js/main.js").is_file() {
        println!("cargo::error=The web UI is not built yet: run `cd ui && npm ci && npm run build` first, then build FinStats again.");
    }
}
