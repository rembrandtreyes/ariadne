#!/usr/bin/env bash
# Build Ariadne, index a clone of this repository (plus files with hostile names), serve the dashboard,
# and run the end-to-end suite against it.
#   ./run.sh            uses target/release/ariadne (builds it if missing)
#   ARIADNE_BIN=... ./run.sh
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
BIN="${ARIADNE_BIN:-$ROOT/target/release/ariadne}"
PORT="${ARIADNE_E2E_PORT:-1347}"
[ -x "$BIN" ] || (cd "$ROOT" && cargo build --release)

WORK="$(mktemp -d)"
cleanup() { [ -n "${PID:-}" ] && kill "$PID" 2>/dev/null || true; rm -rf "$WORK"; }
trap cleanup EXIT

git clone -q --no-local "$ROOT" "$WORK/repo"
# Hostile names: these must render as text, never run as script.
mkdir -p "$WORK/repo/src/a');window.__pwned=1;('"
printf 'def handler():\n    return helper()\n\ndef helper():\n    return 1\n' > "$WORK/repo/src/a');window.__pwned=1;('/evil.py"
printf 'def x():\n    return 2\n' > "$WORK/repo/src/<img src=x onerror=window.__pwned=2>.py"
(cd "$WORK/repo" && git add -A && git -c user.email=e2e@example.invalid -c user.name=e2e commit -qm "e2e: hostile names")
(cd "$WORK/repo" && "$BIN" index . >/dev/null)
(cd "$WORK/repo" && exec "$BIN" dash --port "$PORT" >"$WORK/dash.log" 2>&1) &
PID=$!
for _ in $(seq 1 100); do curl -sf "http://127.0.0.1:$PORT/api/health" >/dev/null && break; sleep 0.1; done

ARIADNE_URL="http://127.0.0.1:$PORT" node --test --test-concurrency=1 "$HERE"/*.test.cjs
