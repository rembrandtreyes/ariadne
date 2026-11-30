#!/usr/bin/env bash
# Score Ariadne's call edges against compiler-grade SCIP indexes.
#
# Usage: bench/oracle/run.sh [--gate] [--lang rust,typescript,python]
#                            [--set gate|holdout|blind|bench|bench-hard|breadth|breadth-holdout
#                                   |breadth-2|breadth-2-holdout]
#                            [--json FILE] [--debug]
#
#   --gate    exit 1 unless every repository meets every target
#   --lang    limit the run to some languages
#   --set     repository set from repos.json (default: gate)
#   --json    write the full report, with example misses, to FILE
#   --debug   use a debug build of ariadne (default: release)
#
# Needs cargo, git, python3, node/npm and rust-analyzer
# (`rustup component add rust-analyzer`); the sets of other languages need
# their toolchains, `go` among them (bench/oracle/README.md). Checkouts,
# indexers and SCIP indexes are cached under bench/oracle/.cache/.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROFILE="release"
ARGS=()
while [ $# -gt 0 ]; do
    case "$1" in
        --debug) PROFILE="debug" ;;
        -h|--help) sed -n '2,18p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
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

exec python3 "$ROOT/bench/oracle/oracle.py" \
    --binary "$ROOT/target/$PROFILE/ariadne" "${ARGS[@]+"${ARGS[@]}"}"
