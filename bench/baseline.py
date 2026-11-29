#!/usr/bin/env python3
"""Baseline measurements for an Ariadne index, printed as JSON.

Indexes a copy of a target directory with a built `ariadne` binary, then
reports edge-resolution counts read from the index database, the size of the
MCP tool surface as served over stdio, and wall-clock timings.

Only the Python standard library is used. Run through `bench/baseline.sh`,
which builds the binary first.
"""

import argparse
import json
import os
import shutil
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time

# Resolution labels that link a call by choosing among same-named symbols in
# other files without import, qualifier or type evidence.
CROSS_FILE_FALLBACK = {
    "same_service",
    "import_file_affinity",
    "exported_fallback",
    "global_fallback",
    "name_fallback",
}


def run_index(binary, workdir):
    """Index `workdir` from scratch and return elapsed seconds."""
    db = os.path.join(workdir, ".ariadne.db")
    for suffix in ("", "-wal", "-shm"):
        try:
            os.remove(db + suffix)
        except FileNotFoundError:
            pass
    start = time.perf_counter()
    subprocess.run(
        [binary, "index", "."],
        cwd=workdir,
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    return time.perf_counter() - start


def table_columns(conn, table):
    return {row[1] for row in conn.execute(f"PRAGMA table_info({table})")}


def edge_counts(db_path):
    conn = sqlite3.connect(db_path)
    out = {}
    out["files"] = conn.execute("SELECT COUNT(*) FROM files").fetchone()[0]
    out["symbols"] = conn.execute("SELECT COUNT(*) FROM symbols").fetchone()[0]
    total, linked = conn.execute(
        "SELECT COUNT(*), COALESCE(SUM(callee_symbol_id IS NOT NULL), 0) FROM calls"
    ).fetchone()
    out["call_sites"] = total
    out["linked"] = linked
    out["by_resolution"] = dict(
        conn.execute(
            "SELECT COALESCE(resolution, 'null'), COUNT(*) FROM calls "
            "GROUP BY 1 ORDER BY 2 DESC, 1"
        ).fetchall()
    )
    non_unique = dict(
        conn.execute(
            "SELECT COALESCE(c.resolution, 'null'), COUNT(*) "
            "FROM calls c JOIN symbols s ON s.id = c.callee_symbol_id "
            "WHERE (SELECT COUNT(*) FROM symbols s2 WHERE s2.name = s.name) > 1 "
            "GROUP BY 1 ORDER BY 2 DESC, 1"
        ).fetchall()
    )
    out["linked_to_non_unique_name"] = {
        "total": sum(non_unique.values()),
        "by_resolution": non_unique,
    }
    if "candidate_count" in table_columns(conn, "calls"):
        # Newer schema: the resolver records how many candidates it chose from.
        out["tie_break_links"] = conn.execute(
            "SELECT COUNT(*) FROM calls WHERE callee_symbol_id IS NOT NULL "
            "AND candidate_count > 1 AND evidence_kind = 'tie_break'"
        ).fetchone()[0]
    else:
        out["tie_break_links"] = sum(
            n for label, n in non_unique.items() if label in CROSS_FILE_FALLBACK
        )
    new_rows = conn.execute(
        "SELECT f.path, s.line_start, COUNT(c.id) "
        "FROM symbols s JOIN files f ON f.id = s.file_id "
        "LEFT JOIN calls c ON c.callee_symbol_id = s.id "
        "WHERE s.name = 'new' GROUP BY s.id ORDER BY 3 DESC, 1, 2"
    ).fetchall()
    out["definitions_named_new"] = len(new_rows)
    out["most_linked_new"] = (
        {"path": new_rows[0][0], "line": new_rows[0][1], "edges": new_rows[0][2]}
        if new_rows
        else None
    )
    top = conn.execute(
        "SELECT s.name, COUNT(*) FROM calls c JOIN symbols s "
        "ON s.id = c.callee_symbol_id GROUP BY s.id ORDER BY 2 DESC, 1 LIMIT 1"
    ).fetchone()
    conn.close()
    return out, (top[0] if top else None)


class McpSession:
    """Minimal newline-delimited JSON-RPC client for `ariadne serve`."""

    def __init__(self, binary, workdir):
        self.proc = subprocess.Popen(
            [binary, "serve"],
            cwd=workdir,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
        )
        self.next_id = 1

    def request(self, method, params=None):
        msg = {"jsonrpc": "2.0", "id": self.next_id, "method": method}
        if params is not None:
            msg["params"] = params
        self.next_id += 1
        self.proc.stdin.write((json.dumps(msg) + "\n").encode())
        self.proc.stdin.flush()
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise RuntimeError(f"server closed the stream during {method}")
            reply = json.loads(line)
            if reply.get("id") == msg["id"]:
                if "error" in reply:
                    raise RuntimeError(f"{method} failed: {reply['error']}")
                return reply["result"]

    def notify(self, method):
        msg = {"jsonrpc": "2.0", "method": method}
        self.proc.stdin.write((json.dumps(msg) + "\n").encode())
        self.proc.stdin.flush()

    def close(self):
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=5)
        except Exception:
            self.proc.kill()


def percentile(values, pct):
    ordered = sorted(values)
    index = min(len(ordered) - 1, max(0, round(pct / 100 * (len(ordered) - 1))))
    return ordered[index]


def mcp_measurements(binary, workdir, symbol, calls):
    session = McpSession(binary, workdir)
    try:
        init = session.request(
            "initialize",
            {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "ariadne-baseline", "version": "0"},
            },
        )
        session.notify("notifications/initialized")
        tools = session.request("tools/list")["tools"]
        surface = {
            "tools": len(tools),
            "definition_bytes": len(
                json.dumps(tools, separators=(",", ":"), ensure_ascii=False).encode()
            ),
            "protocol": init.get("protocolVersion"),
        }
        names = {tool["name"] for tool in tools}
        latency = {}
        probes = [
            ("search", ("search_symbol", "explore"), {"query": symbol}),
            ("impact", ("blast_radius", "impact"), {"symbol": symbol}),
        ]
        for label, candidates, arguments in probes:
            tool = next((name for name in candidates if name in names), None)
            if tool is None or symbol is None:
                continue
            samples = []
            for _ in range(calls):
                start = time.perf_counter()
                session.request("tools/call", {"name": tool, "arguments": arguments})
                samples.append((time.perf_counter() - start) * 1000)
            latency[label] = {
                "tool": tool,
                "calls": calls,
                "p50_ms": round(percentile(samples, 50), 3),
                "p95_ms": round(percentile(samples, 95), 3),
            }
        return surface, latency
    finally:
        session.close()


def cli_search_ms(binary, workdir, symbol, runs):
    samples = []
    for _ in range(runs):
        start = time.perf_counter()
        subprocess.run(
            [binary, "search", symbol],
            cwd=workdir,
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        samples.append((time.perf_counter() - start) * 1000)
    return round(statistics.median(samples), 3)


def git_commit(repo_root):
    try:
        return subprocess.run(
            ["git", "rev-parse", "--short", "HEAD"],
            cwd=repo_root,
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()
    except Exception:
        return None


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--binary", required=True, help="path to the ariadne binary")
    parser.add_argument("--target", required=True, help="directory to index")
    parser.add_argument("--profile", default="debug", help="build profile label")
    parser.add_argument("--runs", type=int, default=3, help="cold index runs")
    parser.add_argument("--calls", type=int, default=50, help="MCP calls per probe")
    parser.add_argument("--repo-root", default=".", help="repository root for the commit hash")
    args = parser.parse_args()

    binary = os.path.abspath(args.binary)
    target = os.path.abspath(args.target)
    if not os.path.isdir(target):
        sys.exit(f"target is not a directory: {target}")

    workdir = tempfile.mkdtemp(prefix="ariadne-baseline-")
    try:
        copy = os.path.join(workdir, os.path.basename(target.rstrip("/")) or "target")
        shutil.copytree(
            target,
            copy,
            ignore=shutil.ignore_patterns(".git", ".ariadne.db*", "target", "node_modules"),
        )
        index_seconds = [run_index(binary, workdir) for _ in range(max(1, args.runs))]
        counts, top_symbol = edge_counts(os.path.join(workdir, ".ariadne.db"))
        surface, latency = mcp_measurements(binary, workdir, top_symbol, args.calls)
        report = {
            "commit": git_commit(args.repo_root),
            "profile": args.profile,
            "target": os.path.relpath(target, os.path.abspath(args.repo_root)),
            **counts,
            "mcp": surface,
            "timing": {
                "cold_index_runs": len(index_seconds),
                "cold_index_seconds_median": round(statistics.median(index_seconds), 3),
                "probe_symbol": top_symbol,
                "mcp": latency,
                "cli_search_ms_median": (
                    cli_search_ms(binary, workdir, top_symbol, 10) if top_symbol else None
                ),
            },
        }
        json.dump(report, sys.stdout, indent=2)
        sys.stdout.write("\n")
    finally:
        shutil.rmtree(workdir, ignore_errors=True)


if __name__ == "__main__":
    main()
