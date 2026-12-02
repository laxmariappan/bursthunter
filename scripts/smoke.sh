#!/usr/bin/env bash
# End-to-end smoke test (PRD §7, task T6.1): generated fixtures, a real server and queue worker, and HTTP only:
# add -> scan -> poll -> review JSON -> apply -> check files -> undo -> checksums.
#
# Everything it makes (data directory, database, photos, logs) lives in one fresh folder under
# .bursthunter-data/fixtures/, which is removed at the end. The server listens on 127.0.0.1 on a free port.
# Photos automation is off. Only processes started here are stopped.
#
#   scripts/smoke.sh                    run everything
#   SMOKE_BROWSER=0 scripts/smoke.sh    skip rendering the pages in a headless Chrome
#   CHROME=/path/to/chrome              the browser to render with (skipped if there is none)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
. "$ROOT/scripts/node-env.sh"

SERVER_PID=""
WORKER_PID=""
CHROME_PID=""
WORK=""
BIN=""
PORT=""
PASSED=0

step() { printf '\n== %s\n' "$1"; }
ok() { printf '  ok: %s\n' "$1"; }
die() { printf '\nsmoke FAILED: %s\n' "$1" >&2; exit 1; }

# --- processes and cleanup ---------------------------------------------------------------------------------------

# Waits up to $2 seconds for process $1 to end.
gone_within() {
  local pid="$1" deadline=$((SECONDS + $2))
  while kill -0 "$pid" 2>/dev/null; do
    [ "$SECONDS" -lt "$deadline" ] || return 1
    sleep 0.2
  done
}

stop_chrome() {
  [ -n "$CHROME_PID" ] || return 0
  kill -TERM "$CHROME_PID" 2>/dev/null || true
  gone_within "$CHROME_PID" 5 || kill -KILL "$CHROME_PID" 2>/dev/null || true
  wait "$CHROME_PID" 2>/dev/null || true
  CHROME_PID=""
}

# Whether $1 is still the queue worker of our binary (and not some other process that got its number).
is_our_worker() {
  case "$(ps -o command= -p "$1" 2>/dev/null)" in
    "$BIN queue:work"*) return 0 ;;
    *) return 1 ;;
  esac
}

# Stops the server; the worker it started has to leave by itself. Returns 1 if anything had to be forced.
stop_app() {
  local clean=0
  [ -n "$SERVER_PID" ] || return 0
  [ -n "$WORKER_PID" ] || WORKER_PID="$(pgrep -P "$SERVER_PID" 2>/dev/null | head -n 1 || true)"
  kill -TERM "$SERVER_PID" 2>/dev/null || true
  if ! gone_within "$SERVER_PID" 15; then
    clean=1
    kill -KILL "$SERVER_PID" 2>/dev/null || true
  fi
  wait "$SERVER_PID" 2>/dev/null || true
  SERVER_PID=""
  if [ -n "$WORKER_PID" ] && ! gone_within "$WORKER_PID" 15 && is_our_worker "$WORKER_PID"; then
    clean=1
    kill -KILL "$WORKER_PID" 2>/dev/null || true
  fi
  return "$clean"
}

# Removes the folder made by this run, and nothing else.
remove_work() {
  [ -n "$WORK" ] || return 0
  case "$WORK" in
    "$ROOT"/.bursthunter-data/fixtures/smoke.????????) ;;
    *) echo "smoke: not removing unexpected path: $WORK" >&2; return 0 ;;
  esac
  if [ -d "$WORK" ] && [ ! -L "$WORK" ] && [ -f "$WORK/.smoke-run-$$" ]; then
    rm -rf -- "$WORK"
  else
    echo "smoke: not removing $WORK: it is not the folder this run made" >&2
  fi
}

cleanup() {
  local status=$?
  trap - EXIT INT TERM HUP
  set +e
  [ "$PASSED" = 1 ] || { [ "$status" -ne 0 ] || status=1; }
  stop_chrome
  stop_app
  if [ "$status" -ne 0 ] && [ -n "$WORK" ] && [ -f "$WORK/server.log" ]; then
    echo "--- server log (last 40 lines)" >&2
    tail -n 40 "$WORK/server.log" >&2
  fi
  remove_work
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

# --- HTTP --------------------------------------------------------------------------------------------------------

# request <expected status> <path> [curl arguments]. Body in $WORK/body, headers in $WORK/headers.
request() {
  local want="$1" path="$2" got
  shift 2
  got="$(curl -q -sS --noproxy '*' --connect-timeout 5 --max-time 30 -D "$WORK/headers" -o "$WORK/body" \
    -w '%{http_code}' "$@" "$BASE$path")" || die "curl failed for $path"
  [ "$got" = "$want" ] || { head -c 2000 "$WORK/body" >&2; die "$path answered $got, expected $want"; }
}

# send <expected status> <path> <JSON body>: a same-origin POST, as the pages make it.
send() {
  request "$1" "$2" -X POST -H 'Sec-Fetch-Site: same-origin' -H 'Accept: application/json' \
    -H 'Content-Type: application/json' --data "$3"
}

# page <path> <output file>: an Inertia page as JSON (DECISIONS "Routes (T4.2)").
page() {
  local version
  request 409 "$1" -H 'X-Inertia: true'
  version="$(awk 'tolower($1) == "x-inertia-version:" { print $2 }' "$WORK/headers" | tr -d '\r')"
  [ -n "$version" ] || die "$1: no x-inertia-version header"
  request 200 "$1" -H 'X-Inertia: true' -H "X-Inertia-Version: $version"
  cp "$WORK/body" "$2"
}

# check <description> <JSON file> <jq filter that must be true> [jq arguments]
check() {
  local what="$1" file="$2" filter="$3"
  shift 3
  jq -e "$@" "$filter" "$file" >/dev/null || { jq -c . "$file" | head -c 3000 >&2; echo >&2; die "$what"; }
  ok "$what"
}

# Polls the status endpoint until the library is ready.
wait_ready() {
  local what="$1" deadline=$((SECONDS + 120)) status
  while :; do
    request 200 "/libraries/$LIBRARY_ID/status"
    status="$(jq -r .status "$WORK/body")"
    case "$status" in
      ready) break ;;
      idle | scanning | grouping | applying | undoing) ;;
      *) jq -c . "$WORK/body" >&2; die "$what ended with status $status" ;;
    esac
    kill -0 "$SERVER_PID" 2>/dev/null || die "the server exited during $what"
    [ "$SECONDS" -lt "$deadline" ] || { jq -c . "$WORK/body" >&2; die "$what did not finish in 120 s"; }
    sleep 0.3
  done
  cp "$WORK/body" "$WORK/status.json"
  ok "$what finished (status ready)"
}

# --- files -------------------------------------------------------------------------------------------------------

mtime_of() {
  if [ "$(uname)" = Darwin ]; then stat -f %Fm "$1"; else stat -c %.9Y "$1"; fi
}

# One line per file in the library: path, SHA-256, modification time, size. Anything but files and folders fails.
snapshot() {
  local out="$1" odd
  odd="$(cd "$LIBRARY" && find . ! -type f ! -type d)"
  [ -z "$odd" ] || die "unexpected entries in the library: $odd"
  (
    cd "$LIBRARY"
    find . -type f | sed 's|^\./||' | LC_ALL=C sort | while IFS= read -r file; do
      sum="$(shasum -a 256 <"$file")"
      printf '%s\t%s\t%s\t%s\n' "$file" "${sum%% *}" "$(mtime_of "$file")" "$(($(wc -c <"$file")))"
    done
  ) >"$out"
}

same() {
  local what="$1" want="$2" got="$3"
  diff -u "$want" "$got" >&2 || die "$what"
  ok "$what"
}

# --- pages in a browser ------------------------------------------------------------------------------------------

# render <path> <text that only the rendered page has>...
RENDERS=0
render() {
  local path="$1" text
  shift
  if [ -z "$BROWSER" ]; then
    echo "  SKIP: $path not rendered in a browser (${NO_BROWSER_REASON})"
    return 0
  fi
  RENDERS=$((RENDERS + 1))
  # Nothing but 127.0.0.1 resolves, and the profile is thrown away with the rest.
  env -i HOME="$WORK/home" TMPDIR="${TMPDIR:-/tmp}" PATH=/usr/bin:/bin \
    "$BROWSER" --headless=new --disable-gpu --no-first-run --no-default-browser-check \
    --disable-background-networking --disable-component-update --disable-sync --use-mock-keychain \
    --password-store=basic --user-data-dir="$WORK/chrome-$RENDERS" \
    --host-resolver-rules='MAP * ~NOTFOUND, EXCLUDE 127.0.0.1' \
    --virtual-time-budget=5000 --dump-dom "$BASE$path" >"$WORK/dom.html" 2>"$WORK/chrome.log" &
  CHROME_PID=$!
  gone_within "$CHROME_PID" 60 || echo "  note: the browser did not exit by itself; stopping it"
  stop_chrome
  pkill -f -- "user-data-dir=$WORK/chrome-$RENDERS" 2>/dev/null || true
  for text in "$@"; do
    grep -qF -- "$text" "$WORK/dom.html" || {
      tail -n 20 "$WORK/chrome.log" >&2
      die "$path did not render \"$text\" in the browser"
    }
  done
  ok "$path renders in headless Chrome: $*"
}

# --- setup -------------------------------------------------------------------------------------------------------

step "prerequisites"
for tool in cargo node npm curl jq shasum lsof pgrep; do
  command -v "$tool" >/dev/null 2>&1 || die "missing tool: $tool"
done
[ ! -e "$ROOT/app/public/hot" ] || die "app/public/hot exists: stop the Vite dev server first"
BROWSER=""
NO_BROWSER_REASON="no Chrome found; set CHROME"
if [ "${SMOKE_BROWSER:-1}" = 0 ]; then
  NO_BROWSER_REASON="SMOKE_BROWSER=0"
else
  for candidate in "${CHROME:-}" "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
    "$(command -v google-chrome || true)" "$(command -v chromium || true)"; do
    if [ -n "$candidate" ] && [ -x "$candidate" ]; then BROWSER="$candidate"; break; fi
  done
fi

step "build frontend and app"
(cd "$ROOT/app" && { [ -d node_modules ] || npm ci --silent; } && npm run --silent build >/dev/null)
(cd "$ROOT/app" && cargo build --quiet)
TARGET="$(cd "$ROOT/app" && cargo metadata --format-version 1 --no-deps | jq -r .target_directory)"
BIN="$TARGET/debug/app"
[ -x "$BIN" ] || die "no binary at $BIN"
ok "built $BIN"

step "fresh folder and fixtures"
mkdir -p "$ROOT/.bursthunter-data/fixtures"
FIXTURES="$(cd "$ROOT/.bursthunter-data/fixtures" && pwd -P)"
[ "$FIXTURES" = "$ROOT/.bursthunter-data/fixtures" ] || die ".bursthunter-data/fixtures is a link to $FIXTURES"
# The path goes into DATABASE_URL, where these mean something else.
case "$FIXTURES" in *'?'* | *'#'* | *'%'*) die "cannot build a database URL for $FIXTURES" ;; esac
WORK="$(mktemp -d "$FIXTURES/smoke.XXXXXXXX")"
: >"$WORK/.smoke-run-$$"
DATA="$WORK/data"
LIBRARY="$WORK/library"
mkdir "$DATA" "$WORK/home" "$WORK/tmp"
(cd "$ROOT" && cargo run --quiet --manifest-path engine/Cargo.toml --example make_fixtures -- "$LIBRARY")
EXPECTED="$WORK/expected.json"
cp "$LIBRARY/expected.json" "$EXPECTED"
check "fixtures describe groups, rejects and singles" "$EXPECTED" \
  '(.groups | length) >= 5 and (.singles | length) >= 5
   and ([.files[].rel_path | split("/") | last] | length == (unique | length))'
jq -r '.groups[] | .best as $best | .members[] | select(. != $best)' "$EXPECTED" | LC_ALL=C sort >"$WORK/rejects"
PHOTOS="$(jq '.files | length' "$EXPECTED")"
GROUPS_WANTED="$(jq '.groups | length' "$EXPECTED")"
REJECTS="$(($(wc -l <"$WORK/rejects")))"
snapshot "$WORK/before.tsv"
REJECT_BYTES="$(awk -F '\t' 'NR == FNR { reject[$1] = 1; next } $1 in reject { sum += $4 } END { print sum + 0 }' \
  "$WORK/rejects" "$WORK/before.tsv")"
ok "$PHOTOS photos, $GROUPS_WANTED groups, $REJECTS expected rejects ($REJECT_BYTES bytes)"

step "start the server and its worker"
for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
  candidate=$((20000 + RANDOM % 20000))
  if [ -z "$(lsof -nP -iTCP:"$candidate" -sTCP:LISTEN -t 2>/dev/null)" ]; then PORT="$candidate"; break; fi
done
[ -n "$PORT" ] || die "found no free port"
BASE="http://127.0.0.1:$PORT"
# A clean environment: nothing from the caller's shell, and a HOME without any photos. A debug build also reads
# app/.env, which the variables here override.
APP_ENVIRONMENT=(
  HOME="$WORK/home" TMPDIR="$WORK/tmp" PATH=/usr/bin:/bin:/usr/sbin:/sbin
  APP_NAME=BurstHunter APP_ENV=local APP_DEBUG=false APP_URL="$BASE" LOG_CHANNEL=stderr LOG_LEVEL=info
  BURSTHUNTER_DATA_DIR="$DATA" DB_CONNECTION=sqlite DATABASE_URL="sqlite://$DATA/bursthunter.sqlite?mode=rwc"
  SESSION_DRIVER=database CACHE_STORE=database QUEUE_CONNECTION=database BROADCAST_CONNECTION=log
  FILESYSTEM_DISK=local MAIL_MAILER=log SMS_SENDER=log INERTIA_SSR=false
  BURSTHUNTER_PHOTOS_AUTOMATION=false BURSTHUNTER_WORKER=true
)
(cd "$ROOT/app" && env -i "${APP_ENVIRONMENT[@]}" "$BIN" migrate --force --no-interaction >"$WORK/migrate.log" 2>&1) ||
  { cat "$WORK/migrate.log" >&2; die "migrate failed"; }
[ -s "$DATA/bursthunter.sqlite" ] || die "migrate did not make the temporary database"
ok "migrated the temporary database"
(cd "$ROOT/app" && exec env -i "${APP_ENVIRONMENT[@]}" "$BIN" serve --port "$PORT") >"$WORK/server.log" 2>&1 &
SERVER_PID=$!
deadline=$((SECONDS + 60))
until [ "$(curl -q -s --noproxy '*' --max-time 5 -o /dev/null -w '%{http_code}' "$BASE/" || true)" = 200 ]; do
  kill -0 "$SERVER_PID" 2>/dev/null || die "the server exited while starting"
  [ "$SECONDS" -lt "$deadline" ] || die "no 200 from $BASE/ within 60 s"
  sleep 0.3
done
# Before anything is posted: the listener on this port is the process started here.
[ "$(lsof -nP -iTCP:"$PORT" -sTCP:LISTEN -t)" = "$SERVER_PID" ] || die "port $PORT is not served by our process"
WORKER_PID="$(pgrep -P "$SERVER_PID" || true)"
[ -n "$WORKER_PID" ] && is_our_worker "$WORKER_PID" || die "the server did not start exactly one queue worker"
ok "GET / is 200 on $BASE (server $SERVER_PID, worker $WORKER_PID)"

step "loopback only"
listening="$(lsof -nP -a -p "$SERVER_PID" -iTCP -sTCP:LISTEN -Fn | grep '^n' || true)"
[ "$listening" = "n127.0.0.1:$PORT" ] || die "the server listens on: $listening"
[ -z "$(lsof -nP -a -p "$WORKER_PID" -iTCP -sTCP:LISTEN -t 2>/dev/null)" ] || die "the worker listens on a port"
ok "lsof: the only listener is 127.0.0.1:$PORT; the worker has none"
request 400 / -H 'Host: photos.example.com'
ok "a foreign Host header gets 400"

step "home page"
request 200 /
grep -qi '^content-type: text/html' "$WORK/headers" || die "/ is not HTML"
grep -qF 'data-page' "$WORK/body" || die "/ carries no Inertia page"
grep -oE '/build/assets/[A-Za-z0-9._-]+\.(js|css)' "$WORK/body" | LC_ALL=C sort -u >"$WORK/assets" || true
grep -q '\.js$' "$WORK/assets" && grep -q '\.css$' "$WORK/assets" || die "/ does not load the built script and styles"
while IFS= read -r asset; do request 200 "$asset"; done <"$WORK/assets"
ok "/ is an Inertia HTML page and its $(($(wc -l <"$WORK/assets"))) built assets are served"
page / "$WORK/home.json"
check "Home starts with no libraries (the database is fresh)" "$WORK/home.json" \
  '.component == "Home" and .props.libraries == []'
render / "No libraries yet" "Add your first library"

step "add library"
send 302 /libraries "$(jq -nc --arg path "$LIBRARY" '{kind: "folder", path: $path}')"
page / "$WORK/home.json"
check "Home lists the new library" "$WORK/home.json" \
  '(.props.libraries | length) == 1 and .props.libraries[0].path == $path and .props.libraries[0].kind == "folder"' \
  --arg path "$LIBRARY"
LIBRARY_ID="$(jq -r '.props.libraries[0].id' "$WORK/home.json")"

step "scan"
send 302 "/libraries/$LIBRARY_ID/scan" '{}'
wait_ready "scan"
check "every photo was analysed without problems" "$WORK/status.json" \
  '.progress_done == $n and .progress_total == $n and .error == null and .problem_count == 0
   and .unsupported_count == 0' --argjson n "$PHOTOS"
snapshot "$WORK/scanned.tsv"
same "scanning left the library untouched (every file, SHA-256 and mtime)" "$WORK/before.tsv" "$WORK/scanned.tsv"
# The server's and worker's databases: the temporary one and no other.
databases="$(lsof -nP -p "$SERVER_PID,$WORKER_PID" -Fn | sed -n 's/^n//p' | grep '\.sqlite' || true)"
[ -n "$databases" ] || die "lsof shows no open database"
foreign="$(printf '%s\n' "$databases" | grep -vF "$DATA/" || true)"
[ -z "$foreign" ] || die "a database outside the temporary data folder is open: $foreign"
ok "only the temporary database is open"

# Review groups in the terms of expected.json. File names are unique in the fixtures (checked above).
review_groups() {
  jq -S --slurpfile expected "$EXPECTED" '
    ($expected[0].files | map({key: (.rel_path | split("/") | last), value: .rel_path}) | from_entries) as $path
    | [.props.groups.data[]
       | {kind,
          best: ([.photos[] | select(.is_best) | $path[.name]]
                 | if length == 1 then .[0] else error("a group without exactly one best shot") end),
          members: [.photos[] | $path[.name]]}]
    | sort_by(.members)' "$1"
}
jq -S '[.groups[] | {kind, best, members}] | sort_by(.members)' "$EXPECTED" >"$WORK/groups.expected"

# check_review <page JSON>: groups, members, keepers and decisions as expected.json says.
check_review() {
  review_groups "$1" >"$WORK/groups.actual" || die "cannot read the review groups"
  same "review groups, members and keepers match expected.json exactly" "$WORK/groups.expected" "$WORK/groups.actual"
  check "all groups are on one page" "$1" \
    '.component == "Review" and .props.groups.total == $n and (.props.groups.data | length) == $n
     and .props.groups.last_page == 1' --argjson n "$GROUPS_WANTED"
  check "the best shot of each group is kept, every other photo rejected" "$1" \
    '[.props.groups.data[].photos[] | .decision == (if .is_best then "keep" else "reject" end)] | all'
  check "the keeper has its group's highest score" "$1" \
    '[.props.groups.data[] | ([.photos[] | select(.is_best)][0].score) == ([.photos[].score] | max)] | all'
  check "no single photo is in any group" "$1" \
    '([.props.groups.data[].photos[].name]) as $grouped
     | [$expected[0].singles[] | split("/") | last | IN($grouped[]) | not] | all' --slurpfile expected "$EXPECTED"
  check "stats count the photos, groups and rejects" "$1" \
    '.props.library.stats | .photos == $photos and .groups == $groups and .rejects_pending == $rejects
     and .reclaimable_bytes == $bytes and .groups_all_rejected == 0' \
    --argjson photos "$PHOTOS" --argjson groups "$GROUPS_WANTED" --argjson rejects "$REJECTS" \
    --argjson bytes "$REJECT_BYTES"
}

step "review JSON"
page "/libraries/$LIBRARY_ID/review" "$WORK/review.json"
check_review "$WORK/review.json"
# Names alone could be attached to the wrong files: compare what each id actually serves.
jq -r --slurpfile expected "$EXPECTED" '
  ($expected[0].files | map({key: (.rel_path | split("/") | last), value: .rel_path}) | from_entries) as $path
  | .props.groups.data[].photos[] | [$path[.name], .full_url, .thumb_url] | @tsv' "$WORK/review.json" >"$WORK/urls"
served=0
while IFS="$(printf '\t')" read -r rel full thumb; do
  request 200 "$full"
  sum="$(shasum -a 256 <"$WORK/body")"
  [ "${sum%% *}" = "$(awk -F '\t' -v path="$rel" '$1 == path { print $2 }' "$WORK/before.tsv")" ] ||
    die "$full does not serve the bytes of $rel"
  request 200 "$thumb"
  grep -qi '^content-type: image/jpeg' "$WORK/headers" || die "$thumb is not a JPEG"
  served=$((served + 1))
done <"$WORK/urls"
ok "$served grouped photos: full view is byte-identical to its file, thumbnail is a JPEG"
page / "$WORK/home.json"
check "Home shows the library's stats" "$WORK/home.json" \
  '.props.libraries[0] | .status == "ready" and .stats.photos == $photos and .stats.groups == $groups
   and .stats.rejects_pending == $rejects' \
  --argjson photos "$PHOTOS" --argjson groups "$GROUPS_WANTED" --argjson rejects "$REJECTS"
render / "Your libraries" "Review $GROUPS_WANTED groups" "Rejects pending"
render "/libraries/$LIBRARY_ID/review" "Reject others" "Open $(head -n 1 "$WORK/urls" | cut -f 1 | sed 's|.*/||')"

step "apply"
send 422 "/libraries/$LIBRARY_ID/apply" '{"rejects_fingerprint":"0000000000000000000000000000000000000000000000000000000000000000"}'
snapshot "$WORK/refused.tsv"
same "an apply with a wrong fingerprint is refused and moves nothing" "$WORK/before.tsv" "$WORK/refused.tsv"
send 302 "/libraries/$LIBRARY_ID/apply" "$(jq -c '{rejects_fingerprint: .props.library.stats.rejects_fingerprint}' "$WORK/review.json")"
wait_ready "apply"
page "/libraries/$LIBRARY_ID/review" "$WORK/applied.json"
check "the batch reports exactly the rejects as moved" "$WORK/applied.json" \
  '.props.library | .last_batch.status == "applied" and .last_batch.files_moved == $n
   and .last_batch.bytes_moved == $bytes and .last_batch.files_failed == 0 and .last_batch.groups_skipped == 0
   and .last_batch.error == null and .last_batch.error_kind == null and .undo_batch.id == .last_batch.id
   and .stats.rejects_pending == 0 and .stats.photos == $left' \
  --argjson n "$REJECTS" --argjson bytes "$REJECT_BYTES" --argjson left "$((PHOTOS - REJECTS))"
check "nothing is left to review" "$WORK/applied.json" '.props.groups.total == 0 and .props.groups.data == []'
BATCH_ID="$(jq -r '.props.library.undo_batch.id' "$WORK/applied.json")"

step "files after apply"
[ -d "$LIBRARY/_bursthunter_review" ] || die "there is no _bursthunter_review folder"
BATCH="$(ls -A "$LIBRARY/_bursthunter_review")"
printf '%s\n' "$BATCH" | grep -qE '^[0-9]{8}-[0-9]{6}(-[0-9]+)?$' || die "expected one batch folder, found: $BATCH"
MANIFEST="_bursthunter_review/$BATCH/manifest.json"
[ -f "$LIBRARY/$MANIFEST" ] || die "there is no $MANIFEST"
snapshot "$WORK/applied.tsv"
# Everything as before, except that each reject now sits under the batch folder with the same bytes and mtime.
awk -F '\t' -v OFS='\t' -v prefix="_bursthunter_review/$BATCH/" \
  'NR == FNR { reject[$1] = 1; next } $1 in reject { $1 = prefix $1 } { print }' \
  "$WORK/rejects" "$WORK/before.tsv" | LC_ALL=C sort >"$WORK/applied.expected"
awk -F '\t' -v manifest="$MANIFEST" '$1 != manifest' "$WORK/applied.tsv" | LC_ALL=C sort >"$WORK/applied.actual"
same "exactly the $REJECTS rejects moved into $BATCH; keepers and singles stayed" \
  "$WORK/applied.expected" "$WORK/applied.actual"
while IFS= read -r single; do
  [ -f "$LIBRARY/$single" ] || die "single photo $single was moved"
done < <(jq -r '.singles[]' "$EXPECTED")
ok "no single photo was moved"
awk -F '\t' -v OFS='\t' -v prefix="_bursthunter_review/$BATCH/" \
  'NR == FNR { reject[$1] = 1; next } $1 in reject { print $1, prefix $1, $4, $2 }' \
  "$WORK/rejects" "$WORK/before.tsv" | LC_ALL=C sort >"$WORK/manifest.expected"
jq -r '.files[] | [.from, .to, .size, .sha256] | @tsv' "$LIBRARY/$MANIFEST" | LC_ALL=C sort >"$WORK/manifest.actual"
same "the manifest lists each reject with from, to, size and SHA-256" "$WORK/manifest.expected" "$WORK/manifest.actual"
check "the manifest names its version and batch" "$LIBRARY/$MANIFEST" \
  '.version == 1 and .batch == $batch' --arg batch "$BATCH"

step "undo"
send 302 "/batches/$BATCH_ID/undo" '{}'
wait_ready "undo"
page "/libraries/$LIBRARY_ID/review" "$WORK/undone.json"
check "the batch is undone" "$WORK/undone.json" \
  '.props.library | .last_batch.id == $id and .last_batch.status == "undone" and .last_batch.undone_at != null
   and .last_batch.error == null and .last_batch.error_kind == null and .undo_batch == null' \
  --argjson id "$BATCH_ID"
snapshot "$WORK/undone.tsv"
awk -F '\t' -v manifest="$MANIFEST" '$1 != manifest' "$WORK/undone.tsv" >"$WORK/undone.actual"
same "undo restored every file byte-identical (SHA-256, mtime, size); only the manifest is left over" \
  "$WORK/before.tsv" "$WORK/undone.actual"
grep -F "$MANIFEST" "$WORK/applied.tsv" >"$WORK/manifest.applied"
grep -F "$MANIFEST" "$WORK/undone.tsv" >"$WORK/manifest.undone" || die "undo removed the manifest"
same "the manifest was not rewritten" "$WORK/manifest.applied" "$WORK/manifest.undone"
check_review "$WORK/undone.json"

step "shutdown"
if grep -qiE 'panicked|database is locked' "$WORK/server.log"; then die "the server log reports a panic or a lock"; fi
ok "no panic or database lock in the server log"
server="$SERVER_PID"
worker="$WORKER_PID"
stop_app || die "the server or its worker had to be killed"
kill -0 "$server" 2>/dev/null && die "the server is still running"
kill -0 "$worker" 2>/dev/null && die "the worker is still running"
[ -z "$(lsof -nP -iTCP:"$PORT" -sTCP:LISTEN -t 2>/dev/null)" ] || die "port $PORT is still being listened on"
ok "server and worker are gone, port $PORT is closed"

PASSED=1
printf '\nsmoke OK\n'
