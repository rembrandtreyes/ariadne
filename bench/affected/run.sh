#!/usr/bin/env bash
# Replay pull requests of pinned TypeScript repositories and score the tests
# `ariadne check` lists against the test files each pull request changed.
#
# Usage: bench/affected/run.sh [--repo NAME[,NAME]] [--prs N] [--json FILE]
#        bench/affected/run.sh report [--json FILE]
#
# Needs cargo, git and python3. Clones and worktrees are cached under
# bench/affected/.cache/. See bench/affected/README.md.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
case "${1:-}" in
    -h|--help) sed -n '2,9p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    report) shift; exec python3 "$ROOT/bench/affected/run.py" report "$@" ;;
esac

cd "$ROOT"
cargo build --release --quiet
exec python3 "$ROOT/bench/affected/run.py" run --binary "$ROOT/target/release/ariadne" "$@"
