#!/usr/bin/env python3
"""Check text-derived answer keys against a compiler index.

    crosscheck.py --repo axum --scip PATH

`PATH` is a SCIP index of the pinned checkout (`rust-analyzer scip .` run in
`.cache/repos/axum`). For every structural task of the repository, the
callers the compiler reports are compared with the key in tasks.json.
"""

import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "oracle"))
import common  # noqa: E402
import keys  # noqa: E402
import oracle as oracle_module  # noqa: E402
import scip  # noqa: E402


class Compiler:
    def __init__(self, checkout, scip_path, language):
        self.oracle = oracle_module.Oracle(checkout, scip_path, language)
        # symbol key -> (path, name) of its definition
        self.where = {}
        for path, defs in self.oracle.defs_by_path.items():
            for line, col, end, key, _enclosing in defs:
                self.where.setdefault(key, (path, self.oracle.text(path, line, col, end), line + 1))
        self.callers = {}
        for path, doc in self.oracle.docs.items():
            for occ in doc.occurrences:
                if occ.is_definition or not occ.symbol or occ.roles & scip.ROLE_IMPORT:
                    continue
                key = self.oracle.key(path, occ.symbol)
                if not self.oracle.function_like(key) or not self.oracle.call_position(path, occ):
                    continue
                caller = self.oracle.enclosing_function(path, occ.line, occ.col)
                self.callers.setdefault(key, set()).add(caller)

    def key_of(self, path, name):
        found = [k for k, (p, n, _line) in self.where.items() if p == path and n == name]
        found = [k for k in found if self.oracle.function_like(k)]
        if len(found) != 1:
            raise SystemExit(f"{path}: {len(found)} compiler definitions named {name}")
        return found[0]

    def callers_of(self, key):
        """Calling functions as (path, name); module-level callers are left out."""
        out = set()
        for caller in self.callers.get(key, ()):
            if caller in self.where and caller != key:
                path, name, _line = self.where[caller]
                out.add((path, name, caller))
        return out


def pairs(items):
    return {(item["file"], item["name"]) for item in items}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repo", required=True)
    parser.add_argument("--scip", required=True)
    args = parser.parse_args()

    (repo,) = common.load_repos([args.repo])
    checkout = common.checkout_path(repo)
    compiler = Compiler(checkout, args.scip, repo["language"])
    index = keys.load_index(repo)
    with open(os.path.join(common.HOME, "tasks.json")) as handle:
        tasks = [t for t in json.load(handle)["tasks"] if t["repo"] == repo["name"]]

    failed = 0
    for task in tasks:
        kind = task["type"]
        if kind == "string":
            continue
        target = compiler.key_of(task["file"], task["target"])
        direct = compiler.callers_of(target)
        if kind == "callers":
            got = {(p, n) for p, n, _k in direct}
        elif kind in ("impact", "tests"):
            reached = set(direct)
            for _p, _n, key in direct:
                reached |= compiler.callers_of(key)
            got = {(p, n) for p, n, k in reached if k != target}
            if kind == "tests":
                tests = {(f.path, f.name) for f in index.functions if f.is_test}
                got &= tests
        else:  # path: every hop of the example chain is a compiler edge
            chain = task["key"]
            hops = []
            for caller, callee in zip(chain, chain[1:]):
                callee_key = compiler.key_of(callee["file"], callee["name"])
                names = {(p, n) for p, n, _k in compiler.callers_of(callee_key)}
                hops.append((caller["file"], caller["name"]) in names)
            same = all(hops)
            failed += not same
            print(f"{task['id']:<16} {'agrees' if same else 'DIFFERS'}  hops confirmed: {hops}")
            continue
        want = pairs(task["key"])
        same = got == want
        failed += not same
        print(f"{task['id']:<16} {'agrees' if same else 'DIFFERS'}  key {len(want)}, compiler {len(got)}")
        for extra in sorted(got - want):
            print(f"    compiler only: {extra}")
        for missing in sorted(want - got):
            print(f"    key only:      {missing}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
