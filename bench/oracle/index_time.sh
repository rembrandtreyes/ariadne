#!/usr/bin/env bash
# Compare cold index time of this checkout against an earlier commit, on the
# pinned oracle repositories.
#
# Usage: bench/oracle/index_time.sh [--gate] [--base REF] [--runs N]
#
#   --base REF  commit to compare against (default: cc2c5c5, the commit the
#               resolver work started from)
#   --runs N    index runs per binary and repository; the median is used
#               (default: 5)
#   --gate      exit 1 if any repository indexes more than 1.5x slower
#
# Both binaries are release builds. The base commit is built in a git
# worktree under bench/oracle/.cache/. Run bench/oracle/run.sh once first so
# the repositories are checked out.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CACHE="$ROOT/bench/oracle/.cache"
BASE="cc2c5c5"
RUNS=5
GATE=0
while [ $# -gt 0 ]; do
    case "$1" in
        --base) BASE="$2"; shift ;;
        --runs) RUNS="$2"; shift ;;
        --gate) GATE=1 ;;
        -h|--help) sed -n '2,16p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
    shift
done

cd "$ROOT"
cargo build --release --quiet
BASE_SHA="$(git rev-parse --short "$BASE")"
WORKTREE="$CACHE/base-$BASE_SHA"
if [ ! -x "$WORKTREE/target/release/ariadne" ]; then
    [ -d "$WORKTREE" ] || git worktree add --quiet --detach "$WORKTREE" "$BASE_SHA"
    (cd "$WORKTREE" && cargo build --release --quiet)
fi

exec python3 - "$ROOT/target/release/ariadne" "$WORKTREE/target/release/ariadne" \
    "$CACHE/repos" "$RUNS" "$GATE" "$BASE_SHA" <<'PY'
import os, statistics, subprocess, sys, time

current, base, repos_dir, runs, gate, base_sha = sys.argv[1:7]
runs, gate = int(runs), gate == "1"

def median_seconds(binary, repo):
    samples = []
    for _ in range(runs):
        for suffix in ("", "-wal", "-shm"):
            try:
                os.remove(os.path.join(repo, ".ariadne.db" + suffix))
            except FileNotFoundError:
                pass
        start = time.perf_counter()
        subprocess.run([binary, "index", "."], cwd=repo, check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        samples.append(time.perf_counter() - start)
    return statistics.median(samples)

repos = sorted(d for d in os.listdir(repos_dir) if os.path.isdir(os.path.join(repos_dir, d, ".git")))
if not repos:
    sys.exit("no checkouts under bench/oracle/.cache/repos; run bench/oracle/run.sh first")
print(f"cold index, release builds, median of {runs} runs")
print(f"{'repository':<12} {'base ' + base_sha:>14} {'current':>10} {'ratio':>8}")
worst = 0.0
for name in repos:
    repo = os.path.join(repos_dir, name)
    before = median_seconds(base, repo)
    after = median_seconds(current, repo)
    ratio = after / before
    worst = max(worst, ratio)
    print(f"{name:<12} {before:>13.2f}s {after:>9.2f}s {ratio:>7.2f}x")
print(f"worst ratio {worst:.2f}x   target <= 1.50x")
if gate and worst > 1.5:
    sys.exit(1)
PY
