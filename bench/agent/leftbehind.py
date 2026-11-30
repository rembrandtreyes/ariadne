#!/usr/bin/env python3
"""Does `ariadne check` catch a caller left behind by a rename?

No agent is run. For each rename of the edit track the rename is made in
full from the compiler's key; then, one at a time, a reference is put back
as it was, as if it had been missed, and `ariadne check --diff HEAD` is
asked for its verdict. The reference counts as caught when the verdict is
BLOCK and a `broken-callers` finding names the function the reference is
written in. A reference written outside any function, such as a `use`
line, has no function to name: it counts when the finding names its file
and line. The report gives the count by the first rule alone as well,
which is how it was first written.

    leftbehind.py run            # writes results/left-behind.json
    leftbehind.py complete       # the verdict on renames an agent finished
    leftbehind.py report

See README.md, "A caller left behind".
"""

import argparse
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "oracle"))
import common  # noqa: E402
import edits  # noqa: E402
import harness  # noqa: E402

OUT = os.path.join(harness.RESULTS, "left-behind.json")
PER_TASK = 6


def sample(places, count=PER_TASK):
    """`count` of the places, spread evenly over them in order."""
    places = sorted(tuple(p) for p in places)
    if len(places) <= count:
        return places
    step = (len(places) - 1) / (count - 1)
    return [places[round(i * step)] for i in range(count)]


def rename_in(line, name, new_name):
    return re.sub(r"(?<![A-Za-z0-9_])" + re.escape(name) + r"(?![A-Za-z0-9_])", new_name, line)


def is_call(after):
    """Does an argument list follow the name: `(`, or `::<T>(`?"""
    return bool(re.match(r"\s*(?:::\s*<[^;{}]*?>\s*)?\(", after))


class Tree:
    """A working copy whose lines can be renamed and put back."""

    def __init__(self, root):
        self.root = root
        self.original = {}

    def lines(self, file):
        if file not in self.original:
            with open(os.path.join(self.root, file), encoding="utf-8") as handle:
                self.original[file] = handle.read().split("\n")
        return self.original[file]

    def write(self, file, renamed, name, new_name):
        """`file` with the 1-based lines in `renamed` carrying the new name."""
        text = list(self.lines(file))
        for line in renamed:
            text[line - 1] = rename_in(text[line - 1], name, new_name)
        with open(os.path.join(self.root, file), "w", encoding="utf-8") as handle:
            handle.write("\n".join(text))


def check(root):
    done = subprocess.run(
        [edits.BINARY, "check", "--diff", "HEAD", "--format", "json"],
        cwd=root, capture_output=True, text=True,
    )  # fmt: skip
    try:
        return json.loads(done.stdout)
    except json.JSONDecodeError:
        return {"verdict": "ERROR", "findings": [], "error": done.stderr[-400:]}


def places_in_findings(report, target):
    """Every place a broken-callers finding names for the target."""
    for finding in report.get("findings", ()):
        if finding.get("rule") != "broken-callers" or f"`{target}`" not in finding.get("message", ""):
            continue
        yield from finding.get("related", ())


def names_in_findings(report, target):
    """`(file, function)` of every caller a broken-callers finding names for the target."""
    return {(p.get("file"), p.get("name")) for p in places_in_findings(report, target)}


def lines_in_findings(report, target):
    """`(file, line)` of every place a broken-callers finding names for the target."""
    return {(p.get("file"), p.get("line")) for p in places_in_findings(report, target)}


def run_task(task, repo):
    import resolved
    import scip

    key = edits.sites(task, repo)
    compiler = resolved.Compiler(repo)
    name, new_name = task["target"], task["target"] + edits.SUFFIX
    root = os.path.join(edits.WORK, "left-behind__" + task["id"])
    edits.discard(repo, root)
    os.makedirs(edits.WORK, exist_ok=True)
    edits.git(["worktree", "add", "--detach", root, "HEAD"], common.checkout_path(repo))
    try:
        tree = Tree(root)
        every = {}
        for file, line in key["definition"] + key["references"]:
            every.setdefault(file, set()).add(line)
        for file, lines in every.items():
            tree.write(file, lines, name, new_name)
        whole = check(root)
        rows = []
        for file, line in sample(key["references"]):
            text = tree.lines(file)[line - 1]
            column = re.search(r"(?<![A-Za-z0-9_])" + re.escape(name) + r"(?![A-Za-z0-9_])", text)
            owner = compiler.oracle.enclosing_function(file, line - 1, column.start() if column else 0)
            inside = scip.descriptor_name(owner[1]) if owner[0] != "file" else None
            call = bool(column) and is_call(text[column.end() :])
            tree.write(file, every[file] - {line}, name, new_name)
            report = check(root)
            tree.write(file, every[file], name, new_name)
            named = names_in_findings(report, name)
            blocked = report["verdict"] == "BLOCK"
            by_function = blocked and inside is not None and (file, inside) in named
            by_line = blocked and inside is None and (file, line) in lines_in_findings(report, name)
            rows.append(
                {
                    "file": file,
                    "line": line,
                    "written_in": inside,
                    "a_call": call,
                    "verdict": report["verdict"],
                    "caught": by_function or by_line,
                    "caught_by_function": by_function,
                    "blocked_for_this_function": report["verdict"] == "BLOCK" and bool(named),
                }
            )
        return {
            "task": task["id"],
            "repo": repo["name"],
            "target": name,
            "references": len(key["references"]),
            "whole_rename_verdict": whole["verdict"],
            "whole_rename_names_a_broken_caller": bool(names_in_findings(whole, name)),
            "left_behind": rows,
        }
    finally:
        edits.discard(repo, root)


COMPLETE = os.path.join(harness.RESULTS, "complete-renames.json")
# The complete renames tried: the ones an agent made in this run and arm,
# on the larger model tier. The scorer found no reference missed in any.
FROM_RUN, FROM_ARM, FROM_TIER = "edit-2", "hook-off", "sonnet"


def complete(args):
    """The verdict on a rename nobody left unfinished.

    A rename made from the compiler's key alone stops where that index
    stops: examples outside the workspace, macro arguments, lines it left
    unresolved. An agent's finished rename does not, so its diff is the
    change to ask about.
    """
    import gzip

    repos = {r["name"]: r for r in common.load_repos()}
    results = []
    for task in edits.edit_tasks():
        if args.tasks and task["id"] not in args.tasks:
            continue
        repo = repos[task["repo"]]
        common.ensure_checkout(repo)
        root = os.path.join(edits.WORK, "complete__" + task["id"])
        edits.discard(repo, root)
        os.makedirs(edits.WORK, exist_ok=True)
        edits.git(["worktree", "add", "--detach", root, "HEAD"], common.checkout_path(repo))
        try:
            name = f"{FROM_ARM}__{task['id']}__{FROM_TIER}"
            with gzip.open(os.path.join(harness.RESULTS, FROM_RUN, "raw", name + ".diff.gz"), "rb") as handle:
                diff = handle.read()
            subprocess.run(["git", "apply", "--unidiff-zero", "-"], cwd=root, input=diff, check=True)
            report = check(root)
            named = sorted(names_in_findings(report, task["target"]))
            results.append(
                {
                    "task": task["id"],
                    "repo": repo["name"],
                    "target": task["target"],
                    "verdict": report["verdict"],
                    "broken_callers_named": [list(place) for place in named],
                }
            )
            print(f"{task['id']}: {report['verdict']}, {len(named)} broken callers named", flush=True)
        finally:
            edits.discard(repo, root)
    if not args.tasks:
        with open(COMPLETE, "w") as handle:
            json.dump(results, handle, indent=1)
            handle.write("\n")


def run(args):
    repos = {r["name"]: r for r in common.load_repos()}
    results = []
    for task in edits.edit_tasks():
        if args.tasks and task["id"] not in args.tasks:
            continue
        common.ensure_checkout(repos[task["repo"]])
        result = run_task(task, repos[task["repo"]])
        caught = sum(r["caught"] for r in result["left_behind"])
        print(f"{task['id']}: caught {caught} of {len(result['left_behind'])}; whole rename {result['whole_rename_verdict']}", flush=True)
        results.append(result)
    if not args.tasks:
        with open(OUT, "w") as handle:
            json.dump(results, handle, indent=1)
            handle.write("\n")
        report(args)


def report(_args):
    with open(OUT) as handle:
        results = json.load(handle)
    finished = {}
    if os.path.exists(COMPLETE):
        with open(COMPLETE) as handle:
            finished = {r["task"]: r for r in json.load(handle)}
    print("| Rename | References | Left behind, one at a time | Caught | The finished rename |")
    print("|---|---|---|---|---|")
    for r in results:
        rows = r["left_behind"]
        done = finished.get(r["task"])
        if done is None:
            clean = "not run"
        elif done["broken_callers_named"]:
            clean = f"{done['verdict']}: {len(done['broken_callers_named'])} callers named broken"
        else:
            clean = f"{done['verdict']}, no caller named broken"
        print(f"| `{r['target']}` ({r['repo']}) | {r['references']} | {len(rows)} | {sum(x['caught'] for x in rows)} | {clean} |")
    rows = [x for r in results for x in r["left_behind"]]
    calls = [x for x in rows if x["a_call"] and x["written_in"]]
    print(f"\nCaught {sum(x['caught'] for x in rows)} of {len(rows)} references left behind.")
    print(f"Of the {len(calls)} that are calls written inside a function: {sum(x['caught'] for x in calls)} caught.")
    others = [x for x in rows if x not in calls]
    print(f"Of the {len(others)} that are not (a `use` line, a function passed as a value): {sum(x['caught'] for x in others)} caught.")
    first_rule = sum(x.get("caught_by_function", x["caught"] and x["written_in"] is not None) for x in rows)
    print(f"By the first rule alone (the finding names the function holding the reference): {first_rule} of {len(rows)}.")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("run")
    p.add_argument("--tasks", nargs="*")
    p = sub.add_parser("complete", help="the verdict on the complete renames an agent made")
    p.add_argument("--tasks", nargs="*")
    sub.add_parser("report")
    args = parser.parse_args()
    {"run": run, "complete": complete, "report": report}[args.command](args)


if __name__ == "__main__":
    main()
