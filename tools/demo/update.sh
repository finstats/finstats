#!/usr/bin/env bash
# Brings the `demo` branch (https://demo.finstats.no/, served by GitHub Pages from the branch) up to a version of FinStats,
# with nobody's hands on it:
#
#   tools/demo/update.sh                 main as it is here: build it, take the demo's answers, check them, commit on demo
#   tools/demo/update.sh --ref v2.5.0    any commit, tag or branch instead of main
#   tools/demo/update.sh --push          and push demo afterwards (Pages publishes it within a minute or two)
#   tools/demo/update.sh --keep          keep the work folder (the built site, the instance's log) for a look afterwards
#
# What it does, in order:
#   1. checks the version out in a worktree of its own (target/demo/src), builds its web UI and a release binary;
#   2. starts it on the QA suite's invented library (qa/run.sh serve, on the screenshots' data, ports 8641-8645);
#   3. walks every page in a headless browser and records every answer, then asks again for every range of days and
#      every question the demo held before (tools/demo/capture.mjs);
#   4. writes the site: the app exactly as it ships, the demo's own files (tools/demo/site), the answers;
#   5. opens the finished site's pages, served as Pages serves it, and runs the QA suite's check of the demo;
#   6. commits it on the `demo` branch, as one commit, in the demo's worktree (made if there is none).
#
# Needs: the QA suite linked in as qa/ (../qa/link.sh), Node, Rust, sqlite3, and a Chromium-like browser (QA_BROWSER).
# The commit skips the pre-commit hook on purpose: the hook refuses everything under data/ in FinStats' own branches,
# and the demo is nothing but invented data under data/. What this script writes is checked instead (capture.mjs fails
# on any loopback address, data folder or session left in an answer).
set -euo pipefail

REF=main PUSH=0 KEEP=0
while [ $# -gt 0 ]; do
  case "$1" in
    --ref) REF="$2"; shift 2 ;;
    --push) PUSH=1; shift ;;
    --keep) KEEP=1; shift ;;
    -h|--help) sed -n '2,25p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "update.sh: unknown argument $1 (see --help)" >&2; exit 2 ;;
  esac
done

ROOT="$(git -C "$(dirname "${BASH_SOURCE[0]}")" rev-parse --show-toplevel)"
QA="$ROOT/qa"
TOOLS="$ROOT/tools/demo"
WORK="$ROOT/target/demo"            # target/ is ignored; the build cache stays between runs
SRC="$WORK/src" SITE="$WORK/site" LOG="$WORK/log"
APP_PORT="${DEMO_APP_PORT:-8641}"
say() { printf '\n\033[1m%s\033[0m\n' "$*"; }
die() { echo "update.sh: $*" >&2; exit 1; }

[ -x "$QA/run.sh" ] || die "the QA suite is not linked in as qa/ (run ../qa/link.sh)"
grep -q QA_SHOWCASE "$QA/run.sh" || die "this QA suite's serve cannot use the screenshots' data (QA_SHOWCASE): update ../qa"
for tool in node npm cargo sqlite3 git; do command -v "$tool" >/dev/null || die "$tool is not installed"; done
COMMIT="$(git -C "$ROOT" rev-parse --verify "$REF^{commit}")" || die "no such commit: $REF"

# The demo's worktree: the one that has the branch checked out already, else one of our own.
DEMO="$(git -C "$ROOT" worktree list --porcelain | awk '/^worktree /{w=substr($0,10)} /^branch refs\/heads\/demo$/{print w}')"
if [ -z "$DEMO" ]; then
  git -C "$ROOT" show-ref --verify --quiet refs/heads/demo || git -C "$ROOT" fetch origin demo:demo
  DEMO="$WORK/demo"
  rm -rf "$DEMO"; git -C "$ROOT" worktree prune
  git -C "$ROOT" worktree add "$DEMO" demo >/dev/null
fi
[ -z "$(git -C "$DEMO" status --porcelain)" ] || die "the demo's worktree ($DEMO) has changes of its own: commit or remove them first"

mkdir -p "$WORK" "$LOG"
SERVE_PID=""
cleanup() {
  # The instance and its pretend servers are one process group (setsid below).
  [ -n "$SERVE_PID" ] && kill -- "-$SERVE_PID" 2>/dev/null || true
  git -C "$ROOT" worktree remove --force "$SRC" 2>/dev/null || true
  [ "$KEEP" = 1 ] || rm -rf "$SITE"
}
trap cleanup EXIT

say "1. Building FinStats at $REF ($(git -C "$ROOT" rev-parse --short "$COMMIT"))"
git -C "$ROOT" worktree remove --force "$SRC" 2>/dev/null || rm -rf "$SRC"
git -C "$ROOT" worktree prune
git -C "$ROOT" worktree add --detach "$SRC" "$COMMIT" >/dev/null
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$SRC/Cargo.toml" | head -1)"
# FinUI and FinMotion at the commits Cargo.toml names: this worktree has no .cargo/config.toml pointing at checkouts.
(cd "$SRC/ui" && npm ci --no-audit --no-fund --silent && npm run --silent build) > "$LOG/ui.log" 2>&1 || { tail -30 "$LOG/ui.log"; die "the web UI does not build"; }
CARGO_TARGET_DIR="$WORK/target" cargo build --release --locked --manifest-path "$SRC/Cargo.toml" -q || die "FinStats does not build"
BIN="$WORK/target/release/finstats"
echo "FinStats $VERSION"

say "2. Starting it on the QA suite's invented library"
for p in $(seq "$APP_PORT" $((APP_PORT + 5))); do
  (exec 3<>"/dev/tcp/127.0.0.1/$p") 2>/dev/null && die "port $p is in use (DEMO_APP_PORT moves the six ports this uses)"
done
rm -f "$WORK/env"
QA_BIN="$BIN" QA_SHOWCASE=1 QA_SERVE_ENV="$WORK/env" \
  QA_APP_PORT="$APP_PORT" QA_JF_PORT=$((APP_PORT + 1)) QA_ARR_PORT=$((APP_PORT + 2)) QA_SINK_PORT=$((APP_PORT + 3)) \
  setsid "$QA/run.sh" serve > "$LOG/serve.log" 2>&1 &
SERVE_PID=$!
for _ in $(seq 1 600); do [ -s "$WORK/env" ] && break; kill -0 "$SERVE_PID" 2>/dev/null || break; sleep 1; done
[ -s "$WORK/env" ] || { tail -30 "$LOG/serve.log"; die "the instance did not start"; }
# shellcheck disable=SC1091
. "$WORK/env"
# Library health is worked out after a look for changes, once it has been worked out at all.
sqlite3 "$QA_DB" "INSERT OR IGNORE INTO settings(key, value) VALUES ('health_computed_at', '0')"
echo "running at $BASE"

say "3. Taking the answers"
rm -rf "$SITE"; mkdir -p "$SITE"
cp -r "$SRC/web/." "$SITE/"
rm -f "$SITE/public.html" "$SITE/update.html"   # a published profile and the update screen: neither has a demo
cp -r "$TOOLS/site/." "$SITE/"
cp "$SRC/LICENSE" "$SITE/LICENSE"
sed -i "s/{{VERSION}}/$VERSION/; s/{{COMMIT}}/$(git -C "$ROOT" rev-parse --short=10 "$COMMIT")/" "$SITE/README.md"
PACKAGES="$(cd "$SRC" && cargo metadata --format-version 1 --locked 2>/dev/null | node -e '
  const m = JSON.parse(require("fs").readFileSync(0, "utf8"));
  console.log(["finui", "finmotion"].map((n) => `${n}=${require("path").dirname(m.packages.find((p) => p.name === n).manifest_path)}`).join(","));')"
OUT="$SITE" QA="$QA" PREVIOUS="$DEMO" PORTS="$APP_PORT,$((APP_PORT + 1)),$((APP_PORT + 2)),$((APP_PORT + 3))" PACKAGES="$PACKAGES" \
  BASE="$BASE" ADMIN_TOKEN="$ADMIN_TOKEN" USER_TOKEN="$USER_TOKEN" QA_DATA="$QA_DATA" \
  WALK_LOG="$LOG" node "$TOOLS/capture.mjs" || die "the answers could not be taken"
kill -- "-$SERVE_PID" 2>/dev/null || true; SERVE_PID=""

say "4. Checking the finished site"
OUT="$SITE" QA="$QA" VERIFY_PORT=$((APP_PORT + 5)) node "$TOOLS/capture.mjs" verify || die "the finished site does not work (kept in $SITE with --keep)"
DEMO_PORT=$((APP_PORT + 4)) node "$QA/checks/demo.mjs" "$SITE" || die "the QA suite's check of the demo fails"

say "5. Committing it on demo"
find "$DEMO" -mindepth 1 -maxdepth 1 ! -name .git -exec rm -rf {} +
cp -r "$SITE/." "$DEMO/"
git -C "$DEMO" add -A
if git -C "$DEMO" diff --cached --quiet; then
  echo "nothing changed: demo is already FinStats $VERSION as it stands"
else
  # --no-verify: see the top of this file.
  git -C "$DEMO" commit -q --no-verify -m "feat: the demo is FinStats $VERSION" \
    -m "Written by tools/demo/update.sh from $(git -C "$ROOT" rev-parse --short=10 "$COMMIT") ($REF): the app as it ships, and the answers of an instance on the QA suite's invented library."
  git -C "$DEMO" log --oneline -1
fi

if [ "$PUSH" = 1 ]; then
  say "6. Pushing demo"
  for wait in 2 4 8 16 0; do
    git -C "$DEMO" push origin demo && break
    [ "$wait" = 0 ] && die "demo could not be pushed"
    sleep "$wait"
  done
fi
