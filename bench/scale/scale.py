#!/usr/bin/env python3
"""Measure Ariadne at three repository sizes.

For each pinned repository: cold index time and peak memory, database size,
the time watch mode takes to absorb a one-file edit, and the latency of MCP
tool calls over stdio. See README.md in this directory.
"""

import argparse
import json
import os
import select
import sqlite3
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "agent"))
import common  # noqa: E402

DB = ".ariadne.db"
# One call per sampled symbol for each of these tools.
# The tools `ariadne serve` offers by default. `audit` answers for the whole
# repository rather than a function, so it is not sampled per function.
SYMBOL_TOOLS = ["explore", "impact", "trace"]

# The three repositories the README's table is about, one per size.
DEFAULT_REPOS = ["axum", "django", "rust"]
SOURCE_SUFFIX = {"rust": ".rs", "python": ".py", "typescript": ".ts"}


def remove_db(checkout):
    for suffix in ("", "-wal", "-shm"):
        try:
            os.remove(os.path.join(checkout, DB + suffix))
        except FileNotFoundError:
            pass


def percentile(values, q):
    """Nearest-rank percentile of a non-empty list."""
    ordered = sorted(values)
    rank = max(1, -(-len(ordered) * q // 100))
    return ordered[int(rank) - 1]


def cold_index(binary, checkout, runs):
    walls, peaks = [], []
    for _ in range(runs):
        remove_db(checkout)
        code, wall, peak, tail = common.timed([binary, "index", "."], cwd=checkout)
        if code != 0:
            sys.exit(f"ariadne index failed in {checkout} (exit {code}):\n{tail}")
        walls.append(wall)
        peaks.append(peak)
    return {
        "runs": [round(w, 3) for w in walls],
        "median_seconds": round(statistics.median(walls), 3),
        "peak_rss_mb": round(max(peaks)),
    }


def database_facts(checkout):
    path = os.path.join(checkout, DB)
    conn = sqlite3.connect(path)
    conn.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    one = lambda sql: conn.execute(sql).fetchone()[0]  # noqa: E731
    facts = {
        "files_indexed": one("SELECT COUNT(*) FROM files"),
        "symbols": one("SELECT COUNT(*) FROM symbols"),
        "call_sites": one("SELECT COUNT(*) FROM calls"),
        "linked_calls": one("SELECT COUNT(*) FROM calls WHERE callee_symbol_id IS NOT NULL"),
    }
    conn.close()
    facts["database_mb"] = round(os.path.getsize(path) / 1048576, 1)
    return facts


def sample_symbols(checkout, count):
    """Evenly spaced functions and methods, in id order: the same every run."""
    conn = sqlite3.connect(os.path.join(checkout, DB))
    rows = conn.execute(
        "SELECT s.name, f.path FROM symbols s JOIN files f ON f.id = s.file_id "
        "WHERE s.kind IN ('function', 'method') AND s.name NOT LIKE '<%' ORDER BY s.id"
    ).fetchall()
    conn.close()
    if not rows:
        return []
    step = max(1, len(rows) // count)
    return rows[::step][:count]


class McpServer:
    """`ariadne serve` over stdio, one request at a time."""

    def __init__(self, binary, checkout):
        self.started = time.perf_counter()
        self.proc = subprocess.Popen(
            [binary, "serve"],
            cwd=checkout,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            bufsize=1,
        )
        self.next_id = 0
        self.request(
            "initialize",
            {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "ariadne-scale", "version": "1"},
            },
        )
        self.startup_seconds = time.perf_counter() - self.started
        self.notify("notifications/initialized")

    def notify(self, method):
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method}) + "\n")
        self.proc.stdin.flush()

    def request(self, method, params=None, timeout=300):
        self.next_id += 1
        message = {"jsonrpc": "2.0", "id": self.next_id, "method": method}
        if params is not None:
            message["params"] = params
        self.proc.stdin.write(json.dumps(message) + "\n")
        self.proc.stdin.flush()
        deadline = time.perf_counter() + timeout
        while True:
            remaining = deadline - time.perf_counter()
            if remaining <= 0 or not select.select([self.proc.stdout], [], [], remaining)[0]:
                raise TimeoutError(f"no answer to {method} within {timeout}s")
            line = self.proc.stdout.readline()
            if not line:
                raise RuntimeError(f"server exited while answering {method}")
            reply = json.loads(line)
            if reply.get("id") == self.next_id:
                return reply

    def call(self, tool, arguments):
        """Seconds the call took, and whether it failed: a protocol error, or
        a tool that answered with an error, as an unknown tool does."""
        start = time.perf_counter()
        reply = self.request("tools/call", {"name": tool, "arguments": arguments})
        seconds = time.perf_counter() - start
        failed = "error" in reply or bool(reply.get("result", {}).get("isError"))
        return seconds, failed

    def close(self):
        self.proc.stdin.close()
        try:
            self.proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.proc.kill()


def query_latency(binary, checkout, symbols):
    server = McpServer(binary, checkout)
    per_tool = {tool: [] for tool in SYMBOL_TOOLS}
    errors = 0
    try:
        for i, (name, _path) in enumerate(symbols):
            following = symbols[(i + 1) % len(symbols)][0]
            for tool in SYMBOL_TOOLS:
                arguments = {
                    "explore": {"query": name},
                    "impact": {"symbol": name},
                    "trace": {"from": name, "to": following},
                }[tool]
                seconds, failed = server.call(tool, arguments)
                per_tool[tool].append(seconds * 1000)
                errors += failed
    finally:
        server.close()
    if errors:
        # A latency of calls that failed measures nothing.
        sys.exit(f"{errors} of {len(symbols) * len(SYMBOL_TOOLS)} tool calls failed")
    every = [ms for values in per_tool.values() for ms in values]
    summary = {
        "server_startup_seconds": round(server.startup_seconds, 3),
        "calls": len(every),
        "errors": errors,
        "p50_ms": round(percentile(every, 50), 2),
        "p95_ms": round(percentile(every, 95), 2),
        "max_ms": round(max(every), 2),
        "by_tool": {
            tool: {"p50_ms": round(percentile(v, 50), 2), "p95_ms": round(percentile(v, 95), 2)}
            for tool, v in per_tool.items()
        },
    }
    return summary


def wait_for(stream, needle, timeout):
    """Read lines until one contains `needle`; return the time it arrived."""
    deadline = time.perf_counter() + timeout
    while True:
        remaining = deadline - time.perf_counter()
        if remaining <= 0 or not select.select([stream], [], [], remaining)[0]:
            raise TimeoutError(f"watch did not log {needle!r} within {timeout}s")
        line = stream.readline()
        if not line:
            raise RuntimeError("watch exited")
        if needle in line:
            return time.perf_counter()


def incremental(binary, checkout, target, timeout):
    """Time watch mode absorbing an edit to one file."""
    proc = subprocess.Popen(
        [binary, "watch"],
        cwd=checkout,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=1,
    )
    path = os.path.join(checkout, target)
    try:
        wait_for(proc.stderr, "Watching for changes", 120)
        time.sleep(1.0)
        edited = time.perf_counter()
        with open(path, "a") as handle:
            handle.write("\n")
        picked_up = wait_for(proc.stderr, "Re-indexing changed files", timeout)
        done = wait_for(proc.stderr, "Incremental reindex complete", timeout)
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=30)
        except subprocess.TimeoutExpired:
            proc.kill()
        subprocess.run(["git", "checkout", "-q", "--", target], cwd=checkout, check=True)
    return {
        "edited_file": target,
        "reindex_seconds": round(done - picked_up, 3),
        "edit_to_done_seconds": round(done - edited, 3),
    }


def measure(binary, repo, runs, samples):
    checkout = common.ensure_checkout(repo)
    files = common.tracked_files(checkout)
    report = {
        "repository": repo["name"],
        "ref": repo["ref"],
        "commit": repo["commit"],
        "size": repo["size"],
        "tracked_files": len(files),
    }
    report["cold_index"] = cold_index(binary, checkout, runs)
    report.update(database_facts(checkout))
    symbols = sample_symbols(checkout, samples)
    report["query_latency"] = query_latency(binary, checkout, symbols)
    suffix = SOURCE_SUFFIX.get(repo["language"], "")
    candidates = [path for _name, path in symbols if path.endswith(suffix)]
    target = candidates[len(candidates) // 2]
    report["incremental"] = incremental(binary, checkout, target, timeout=1800)
    return report


def table(reports):
    head = (
        "| Repository | Files | Cold index | Peak memory | Database | One-file re-index | "
        "Server start | Query p50 | Query p95 |\n|---|---|---|---|---|---|---|---|---|"
    )
    rows = []
    for r in reports:
        q = r["query_latency"]
        rows.append(
            f"| {r['repository']} {r['ref']} | {r['tracked_files']:,} | "
            f"{r['cold_index']['median_seconds']:.1f} s | {r['cold_index']['peak_rss_mb']:,} MB | "
            f"{r['database_mb']:,} MB | {r['incremental']['reindex_seconds']:.1f} s | "
            f"{q['server_startup_seconds']:.2f} s | {q['p50_ms']:.1f} ms | {q['p95_ms']:.1f} ms |"
        )
    return "\n".join([head, *rows])


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--binary", required=True, help="path to the ariadne binary under test")
    parser.add_argument("--repos", help="comma-separated names or sizes (default: axum, django, rust)")
    parser.add_argument("--runs", type=int, default=3, help="cold index runs per repository")
    parser.add_argument("--samples", type=int, default=60, help="symbols sampled for query latency")
    parser.add_argument("--json", help="write the full report to this file")
    args = parser.parse_args()

    binary = os.path.abspath(args.binary)
    repos = common.load_repos(args.repos.split(",") if args.repos else DEFAULT_REPOS)
    reports = []
    for repo in repos:
        print(f"== {repo['name']} ({repo['size']}) ==", file=sys.stderr, flush=True)
        reports.append(measure(binary, repo, args.runs, args.samples))
    version = subprocess.run([binary, "--version"], capture_output=True, text=True).stdout.strip()
    full = {"ariadne": version, "runs_per_repository": args.runs, "repositories": reports}
    if args.json:
        with open(args.json, "w") as handle:
            json.dump(full, handle, indent=2)
            handle.write("\n")
    print(table(reports))


if __name__ == "__main__":
    main()
