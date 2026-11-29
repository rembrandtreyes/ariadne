#!/usr/bin/env python3
"""What the default tools answer for each structural task, with no agent.

For every structural task this calls the one tool a careful agent would
call, with the arguments the question gives, and scores the tool's raw
answer with the benchmark's own scoring. It costs no agent run.

The result bounds what an agent can get from the tools alone: a task the
tools answer at 1.00 can be answered in one call; a task below that needs
the agent to read source as well. Two readings are scored: the linked
callers only, and the linked callers plus `possible_callers` (calls the
index could not link) wherever the answer says the name is defined once.

    python3 bench/agent/ceiling.py [--tasks ID ...] [--show]
"""

import argparse
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import common  # noqa: E402
import harness  # noqa: E402
import keys  # noqa: E402

BINARY = os.path.join(common.ROOT, "target", "release", "ariadne")


class Server:
    """`ariadne serve` over stdio, in one checkout."""

    def __init__(self, checkout, binary=BINARY):
        self.process = subprocess.Popen(
            [binary, "serve"],
            cwd=checkout,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
        )
        self.next_id = 0
        self.request(
            "initialize",
            {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "ceiling", "version": "0"},
            },
        )
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, message):
        self.process.stdin.write(json.dumps(message) + "\n")
        self.process.stdin.flush()

    def request(self, method, params):
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        while True:
            line = self.process.stdout.readline()
            if not line:
                raise RuntimeError(f"server closed during `{method}`")
            reply = json.loads(line)
            if reply.get("id") == self.next_id:
                if "error" in reply:
                    raise RuntimeError(reply["error"])
                return reply["result"]

    def call(self, tool, arguments):
        result = self.request("tools/call", {"name": tool, "arguments": arguments})
        text = result["content"][0]["text"]
        if result.get("isError"):
            raise RuntimeError(text)
        return json.loads(text), len(text)

    def close(self):
        self.process.stdin.close()
        self.process.wait(timeout=30)


def ask(server, task):
    """The one call the question asks for; the answer in both readings."""
    kind = task["type"]
    if kind == "path":
        reply, size = server.call(
            "trace",
            {
                "from": task["source"],
                "from_file": task["source_file"],
                "to": task["target"],
                "to_file": task["file"],
            },
        )
        chain = [{"file": s["file"], "name": s["name"]} for s in reply.get("path") or []]
        return chain, chain, reply, size

    typed = task.get("track") in ("typed", "hard")
    # callers: direct. impact: callers and their callers, or every function
    # that can reach it on the typed track. tests: within two calls.
    depth = {"callers": 1, "tests": 2, "impact": 0 if typed else 2}[kind]
    arguments = {"symbol": task["target"], "file": task["file"], "depth": depth}
    if "line" in task:
        arguments["line"] = task["line"]
    reply, size = server.call("impact", arguments)
    if kind == "tests":
        # The group marked `possible` holds calls the index could not link;
        # those come back below, with the other possible callers.
        linked = [
            {"file": t["file"], "name": t["name"]}
            for group in reply.get("tests", [])
            if not group.get("possible")
            for t in group["tests"]
        ]
        extra = [c for c in reply.get("possible_callers", []) if c.get("test")]
    else:
        linked = [{"file": c["file"], "name": c["name"]} for c in reply.get("callers", [])]
        extra = reply.get("possible_callers", [])
    defined_once = "defined once" in reply.get("possible_callers_note", "")
    both = linked + [{"file": c["file"], "name": c["name"]} for c in extra if defined_once]
    return linked, both, reply, size


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--tasks", nargs="*", help="task ids or repository names")
    parser.add_argument("--show", action="store_true", help="print misses and extras")
    parser.add_argument("--binary", default=BINARY, help="ariadne binary that serves the index")
    args = parser.parse_args()

    repos = {r["name"]: r for r in common.load_repos()}
    servers, indexes, rows = {}, {}, []
    for task in harness.tasks(args.tasks):
        if task["type"] == "string":
            continue
        repo = repos[task["repo"]]
        if repo["name"] not in servers:
            servers[repo["name"]] = Server(common.ensure_checkout(repo), os.path.abspath(args.binary))
        if task["type"] == "path" and repo["name"] not in indexes:
            indexes[repo["name"]] = keys.load_index(repo)
        linked, both, reply, size = ask(servers[repo["name"]], task)
        index = indexes.get(repo["name"])
        a, why_a = harness.score(task, linked, index)
        b, why_b = harness.score(task, both, index)
        rows.append((task["id"], a, why_a, b, why_b, size, "stale" in reply))
        if args.show and task["type"] != "path" and min(a, b) < 1:
            want = {harness.normal(item) for item in task["key"]}
            got = {harness.normal(item) for item in both}
            for path, name in sorted(want - got):
                print(f"    missing  {path}::{name}")
            for path, name in sorted(got - want):
                print(f"    extra    {path}::{name}")
    for server in servers.values():
        server.close()

    print(f"{'task':<24}{'linked':>8}{'+possible':>11}{'bytes':>8}  judged (linked | with possible)")
    for name, a, why_a, b, why_b, size, stale in rows:
        flag = "  STALE" if stale else ""
        print(f"{name:<24}{a:>8.2f}{b:>11.2f}{size:>8}  {why_a} | {why_b}{flag}")
    if rows:
        print(
            f"{'mean':<24}{sum(r[1] for r in rows) / len(rows):>8.3f}"
            f"{sum(r[3] for r in rows) / len(rows):>11.3f}"
        )


if __name__ == "__main__":
    main()
