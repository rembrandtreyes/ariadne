#!/usr/bin/env bash
# Run the agent benchmark: prepare repositories and indexes, run every
# agent, score and report.
#
# Usage: bench/agent/run.sh --run-id NAME [--jobs N] [--arms A ...]
#                           [--tasks T ...] [--tiers haiku sonnet]
#        bench/agent/run.sh --compare FIRST SECOND
#
#   --run-id   name of the results directory under bench/agent/results/
#   --jobs     agents running at once (default 3)
#   --arms     limit to some arms (default: all in arms.json)
#   --tasks    limit to some tasks or repositories
#   --compare  check that run SECOND reproduces run FIRST
#
# A full run is 120 headless `claude -p` runs and is counted in
# results/ledger.json. Finished runs are kept: rerunning the same --run-id
# only fills in what is missing.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
HARNESS="$ROOT/bench/agent/harness.py"

if [ "${1:-}" = "--compare" ]; then
    exec python3 "$HARNESS" compare "$2" "$3"
fi
if [ "${1:-}" = "-h" ] || [ "${1:-}" = "--help" ] || [ $# -eq 0 ]; then
    sed -n '2,17p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
    exit 0
fi

RUN_ID=""
ARGS=("$@")
for ((i = 0; i < ${#ARGS[@]}; i++)); do
    if [ "${ARGS[$i]}" = "--run-id" ]; then RUN_ID="${ARGS[$((i + 1))]}"; fi
done
[ -n "$RUN_ID" ] || { echo "--run-id is required" >&2; exit 2; }

cd "$ROOT"
cargo build --release --quiet
python3 "$HARNESS" prepare
python3 "$HARNESS" run "${ARGS[@]}"
python3 "$HARNESS" report --run-id "$RUN_ID"
