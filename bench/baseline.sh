#!/usr/bin/env bash
# Print baseline measurements for an Ariadne index as JSON.
#
# Usage: bench/baseline.sh [--release] [--target DIR] [--runs N] [--calls N]
#
#   --release     measure an optimized build (default: debug build)
#   --target DIR  directory to index (default: this repository's src/)
#   --runs N      cold index runs; the median is reported (default: 3)
#   --calls N     MCP calls per latency probe (default: 50)
#
# Requires cargo, bash and python3 (standard library only). The target is
# copied to a temporary directory, so the working tree is left untouched.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROFILE="debug"
TARGET="$ROOT/src"
RUNS=3
CALLS=50

while [ $# -gt 0 ]; do
    case "$1" in
        --release) PROFILE="release" ;;
        --target)  TARGET="$2"; shift ;;
        --runs)    RUNS="$2"; shift ;;
        --calls)   CALLS="$2"; shift ;;
        -h|--help) sed -n '2,12p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
    shift
done

cd "$ROOT"
if [ "$PROFILE" = "release" ]; then
    cargo build --release --quiet
else
    cargo build --quiet
fi

exec python3 "$ROOT/bench/baseline.py" \
    --binary "$ROOT/target/$PROFILE/ariadne" \
    --target "$TARGET" \
    --profile "$PROFILE" \
    --runs "$RUNS" \
    --calls "$CALLS" \
    --repo-root "$ROOT"
