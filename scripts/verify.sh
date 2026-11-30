#!/usr/bin/env bash
# Rerun every check this repository's claims rest on, and say for each
# the command, its exit code and the lines that matter.
#
# Usage: scripts/verify.sh [--quick]
#
#   --quick   leave out the checks that index pinned repositories
#             (baseline and the compiler oracles)
#
# Nothing is fetched from a model: the agent benchmarks are judged again
# from the runs committed under bench/agent/results/. The oracle checks
# clone pinned repositories and build compiler indexes on first use; see
# bench/oracle/README.md for what they need.
#
# Exits 0 when every check gave the exit code written beside it. One
# check is expected to fail: the benchmark's original accuracy criterion,
# which was measured and not met.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
QUICK=0
[ "${1:-}" = "--quick" ] && QUICK=1

failures=0
# check <expected exit code> <lines of output to show> <command...>
check() {
    local expected="$1" lines="$2"
    shift 2
    local log
    log="$(mktemp)"
    echo
    echo "\$ $*"
    "$@" > "$log" 2>&1
    local code=$?
    tail -n "$lines" "$log" | sed 's/^/    /'
    rm -f "$log"
    if [ "$code" -eq "$expected" ]; then
        echo "exit $code (as expected)"
    else
        echo "exit $code (EXPECTED $expected)"
        failures=$((failures + 1))
    fi
}

# The whole suite, with its totals in place of the last binary's line.
suite() {
    local log
    log="$(mktemp)"
    echo
    echo "\$ cargo test"
    cargo test > "$log" 2>&1
    local code=$?
    awk '/^test result:/ { binaries += 1; passed += $4; failed += $6 }
         /^test .* FAILED$/ { print "    " $0 }
         END { printf "    %d passed, %d failed, in %d test binaries\n", passed, failed, binaries }' "$log"
    rm -f "$log"
    if [ "$code" -eq 0 ]; then
        echo "exit $code (as expected)"
    else
        echo "exit $code (EXPECTED 0)"
        failures=$((failures + 1))
    fi
}

echo "== Tests, lints, format =="
suite
check 0 2 cargo clippy -- -D warnings
check 0 1 cargo fmt --check
check 0 3 cargo test --quiet --test test_e2e
check 0 3 cargo test --quiet --test test_docs_parity

echo
echo "== The agent benchmark, judged again from the committed runs =="
# The criterion fixed first: more accurate than text search. Not met.
check 1 9 python3 bench/agent/harness.py gate --arm ariadne --run run-4 run-5 \
    --baseline run-1 run-2 run-5
# The criterion as restated: no less accurate, at no more than 60% of the tokens.
check 0 9 python3 bench/agent/harness.py gate --arm ariadne --run run-4 run-5 \
    --baseline run-1 run-2 run-5 --criterion not-lower

echo
echo "== The edit track: callers missed with the pre-edit hook off and on =="
check 1 6 python3 bench/agent/edits.py gate --run-id edit-1
check 1 6 python3 bench/agent/edits.py gate --run-id edit-2
check 0 6 python3 bench/agent/edits.py gate --run-id edit-3
check 0 6 python3 bench/agent/leftbehind.py report

if [ "$QUICK" -eq 0 ]; then
    echo
    echo "== Figures of the README =="
    check 0 4 bash bench/baseline.sh

    echo
    echo "== Call edges against compilers =="
    check 0 5 bash bench/oracle/run.sh --gate
    check 0 6 bash bench/oracle/run.sh --gate --set breadth
    check 0 8 bash bench/oracle/run.sh --gate --set breadth-2
    check 0 8 bash bench/oracle/run.sh --gate --set breadth-2-holdout
fi

echo
if [ "$failures" -eq 0 ]; then
    echo "Every check gave the exit code written beside it."
else
    echo "$failures check(s) did not."
fi
exit "$failures"
