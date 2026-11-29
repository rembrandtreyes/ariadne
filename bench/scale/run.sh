#!/usr/bin/env bash
# Measure index time, memory, database size, incremental re-index and MCP
# query latency on the three pinned repositories.
#
# Usage: bench/scale/run.sh [--repos small,medium,large] [--runs N]
#                           [--samples N] [--json FILE] [--debug]
#
#   --repos    limit the run to some repositories, by name or size
#   --runs     cold index runs per repository (default 3; the median is reported)
#   --samples  symbols sampled for query latency (default 60)
#   --json     write the full report to FILE
#   --debug    use a debug build of ariadne (default: release)
#
# Needs cargo, git and python3. Checkouts are cached under
# bench/agent/.cache/repos/ (the largest is about 500 MB).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROFILE="release"
ARGS=()
while [ $# -gt 0 ]; do
    case "$1" in
        --debug) PROFILE="debug" ;;
        -h|--help) sed -n '2,15p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) ARGS+=("$1") ;;
    esac
    shift
done

cd "$ROOT"
if [ "$PROFILE" = "release" ]; then
    cargo build --release --quiet
else
    cargo build --quiet
fi

exec python3 "$ROOT/bench/scale/scale.py" \
    --binary "$ROOT/target/$PROFILE/ariadne" "${ARGS[@]+"${ARGS[@]}"}"
