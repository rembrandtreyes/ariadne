#!/usr/bin/env python3
"""The edit track: does a pre-edit hook keep an agent from missing callers?

Each task asks a headless agent to rename one function whose name other
functions share. The compiler index says where that function is referred
to, and where its namesakes are. After the run the agent's diff is read:
a reference it left as it was is *missed*; a namesake it renamed is
*wrong*. Every run is made twice, the same but for one thing: with the
hook on, the agent is told the callers of what it is about to edit.

    edits.py tasks                          # the tasks and their reference counts
    edits.py run --run-id edit-1            # both arms, both tiers
    edits.py report --run-id edit-1
    edits.py rescore --run-id edit-1        # judge the saved diffs again
    edits.py gate --run-id edit-1           # exit 0 when the hook arm misses fewer

See README.md, "The edit track".
"""

import argparse
import gzip
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "oracle"))
import common  # noqa: E402
import harness  # noqa: E402

BINARY = os.path.join(common.ROOT, "target", "release", "ariadne")
WORK = os.path.join(common.CACHE, "edits")
ARMS = ("hook-off", "hook-on")
TOOLS = "Read,Grep,Glob,Edit,ToolSearch"
SUFFIX = "_renamed"
# Bumped when the key changes, so cached keys are rebuilt. 2: a namesake line
# holding an occurrence the compiler left unresolved is no longer judged.
KEY_VERSION = 2
OPENING = "You are working in the current directory, a checkout of {repo} at {ref}.\n\n"
CLOSING = "\n\nWhen you are finished, reply with the single word DONE."
# How the change is asked for. `explicit` spells out what a careful rename
# involves; `bare` is the request as a person would type it.
WORDINGS = {
    "explicit": (
        "Rename the function `{target}` that is defined in `{file}` at line {line} to "
        "`{new}`, and update every place that refers to it. Other functions named "
        "`{target}` exist: leave them, and the code that refers to them, exactly as they are. "
        "Change nothing else. Do not build or run anything."
    ),
    "bare": "Rename the function `{target}` that is defined in `{file}` at line {line} to `{new}`.",
}


# --------------------------------------------------------------------------
# Tasks and keys
# --------------------------------------------------------------------------
def edit_tasks():
    """The first two compiler-keyed `callers` tasks of each repository."""
    seen, chosen = {}, []
    for task in harness.tasks():
        if task.get("keyed_by") != "compiler" or task["type"] != "callers":
            continue
        seen[task["repo"]] = seen.get(task["repo"], 0) + 1
        if seen[task["repo"]] <= 2:
            chosen.append(task)
    return chosen


def key_path(task):
    return os.path.join(common.CACHE, "edit-keys", f"{task['id']}-v{KEY_VERSION}.json")


def written(line, name):
    """How many times `name` is written in a line as a whole identifier."""
    return len(re.findall(r"(?<![A-Za-z0-9_])" + re.escape(name) + r"(?![A-Za-z0-9_])", line))


def classify(name, places):
    """Sort the lines where a name is written into what a diff can be judged on.

    `places` maps `(file, line)` to `(source text, references, definitions,
    namesakes)`: the line, and how many of its occurrences of the name the
    compiler resolves to the target, to the target's definition, and to
    anything else.

    - a line with a reference and nothing that contradicts it is a
      **reference**: renaming the function means changing this line;
    - a line where every occurrence written is a namesake is a **namesake**
      line: changing it is a mistake;
    - any other line is **unjudged**: it mixes the two, or holds an
      occurrence the compiler left unresolved, which may be either.
    """
    key = {"definition": [], "references": [], "namesakes": [], "unjudged": []}
    for place in sorted(places):
        text, references, definitions, namesakes = places[place]
        if definitions and not namesakes:
            key["definition"].append(place)
        elif references and not namesakes:
            key["references"].append(place)
        elif namesakes and not references and not definitions and written(text, name) <= namesakes:
            key["namesakes"].append(place)
        else:
            key["unjudged"].append(place)
    return key


def sites(task, repo):
    """Where the target is defined and referred to, and where its namesakes are.

    Lines are 1-based and of the pinned checkout. Read from the compiler
    index once, then cached.
    """
    path = key_path(task)
    if os.path.exists(path):
        with open(path) as handle:
            return json.load(handle)
    import resolved

    compiler = resolved.Compiler(repo)
    target = compiler.key_at(task["file"], task["target"], task.get("line"))
    name = task["target"]
    places = {}
    for file, doc in compiler.oracle.docs.items():
        lines = compiler.oracle.lines.get(file, ())
        for occ in doc.occurrences:
            if not occ.symbol:
                continue
            if compiler.oracle.text(file, occ.line, occ.col, occ.end_col) != name:
                continue
            text = lines[occ.line] if occ.line < len(lines) else ""
            counts = places.setdefault((file, occ.line + 1), [text, 0, 0, 0])
            if compiler.oracle.key(file, occ.symbol) != target:
                counts[3] += 1
            elif occ.is_definition:
                counts[2] += 1
            else:
                counts[1] += 1
    key = classify(name, places)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as handle:
        json.dump(key, handle)
    return key


# --------------------------------------------------------------------------
# Scoring a diff
# --------------------------------------------------------------------------
_HUNK = re.compile(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")


def renamed_lines(diff_text, new_name):
    """`{(file, old line)}` of the lines a diff replaced with the new name.

    A hunk that replaces as many lines as it removes is read line by line;
    any other hunk as a whole.
    """
    renamed, file = set(), None
    lines = diff_text.splitlines()
    at = 0
    while at < len(lines):
        line = lines[at]
        at += 1
        if line.startswith("--- "):
            file = line[6:] if line.startswith("--- a/") else None
            continue
        match = _HUNK.match(line)
        if not match:
            continue
        # The header says how many lines follow, so a line of code that
        # happens to start with `--- ` is not taken for a file header.
        old = int(match.group(1))
        old_count = int(match.group(2) or 1)
        new_count = int(match.group(4) or 1)
        body = lines[at : at + old_count + new_count]
        at += len(body)
        removed = [old + offset for offset in range(old_count)]
        added = [text[1:] for text in body[old_count:]]
        if file is None or not removed:
            continue
        if len(removed) == len(added):
            renamed.update((file, line) for line, text in zip(removed, added) if new_name in text)
        elif any(new_name in text for text in added):
            renamed.update((file, line) for line in removed)
    return renamed


def judge(key, diff_text, new_name):
    """Missed references, wrongly renamed namesakes, and the definition."""
    done = renamed_lines(diff_text, new_name)
    as_set = lambda places: {tuple(p) for p in places}  # noqa: E731
    references, namesakes = as_set(key["references"]), as_set(key["namesakes"])
    return {
        "references": len(references),
        "missed": len(references - done),
        "wrong": len(namesakes & done),
        "definition_renamed": bool(as_set(key["definition"]) & done),
        "missed_places": sorted(references - done)[:40],
        "wrong_places": sorted(namesakes & done)[:40],
    }


# --------------------------------------------------------------------------
# Running
# --------------------------------------------------------------------------
def git(args, cwd, check=True):
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True, check=check)


def worktree(repo, name):
    """A copy of the pinned checkout's tracked files, with an Ariadne index."""
    source = common.checkout_path(repo)
    path = os.path.join(WORK, name)
    discard(repo, path)
    os.makedirs(WORK, exist_ok=True)
    git(["worktree", "add", "--detach", path, "HEAD"], source)
    subprocess.run([BINARY, "index", "--full", "."], cwd=path, capture_output=True, check=True)
    return path


def discard(repo, path):
    git(["worktree", "remove", "--force", path], common.checkout_path(repo), check=False)
    shutil.rmtree(path, ignore_errors=True)
    git(["worktree", "prune"], common.checkout_path(repo), check=False)


def hook_settings(directory):
    """Settings that turn the pre-edit hook on, and nothing else.

    The hook is the command `ariadne install` writes, behind a wrapper that
    notes, per run, each time it ran and each time it had something to say.
    """
    script = os.path.join(directory, "hook.sh")
    path = os.path.join(directory, "hook-settings.json")
    hook = {"type": "command", "command": f'sh "{script}"', "timeout": 20}
    settings = {"hooks": {"PreToolUse": [{"matcher": "Edit|Write|MultiEdit", "hooks": [hook]}]}}
    body = (
        "#!/bin/sh\n"
        f'out=$("{BINARY}" hook pre-edit)\n'
        'if [ -n "$out" ]; then said=spoke; else said=silent; fi\n'
        'if [ -n "$EDIT_HOOK_LOG" ]; then echo "$said" >> "$EDIT_HOOK_LOG"; fi\n'
        "if [ -n \"$out\" ]; then printf '%s\\n' \"$out\"; fi\n"
        "exit 0\n"
    )
    # Runs share the two files; each is put in place whole.
    for target, text in ((script, body), (path, json.dumps(settings))):
        scratch = f"{target}.{os.getpid()}.{threading.get_ident()}"
        with open(scratch, "w") as handle:
            handle.write(text)
        os.replace(scratch, target)
    return path


def track_of(run_dir, wanted=None):
    """What a run id measures: the wording, and whether Ariadne's tools are there.

    Written when the run starts; a later invocation under the same id must
    ask for the same thing.
    """
    path = os.path.join(run_dir, "track.json")
    if os.path.exists(path):
        with open(path) as handle:
            track = json.load(handle)
        if wanted is not None and wanted != track:
            sys.exit(f"{os.path.basename(run_dir)} was started as {track}; use another --run-id")
        return track
    track = wanted or {"wording": "explicit", "mcp_tools": True}
    if wanted is not None:
        with open(path, "w") as handle:
            json.dump(track, handle)
            handle.write("\n")
    return track


def run_one(task, repo, arm, tier, run_dir, budget):
    name = f"{arm}__{task['id']}__{tier}"
    raw = os.path.join(run_dir, "raw", name + ".jsonl.gz")
    result = os.path.join(run_dir, "raw", name + ".json")
    if os.path.exists(result):
        return name, "kept"
    key = sites(task, repo)
    if not harness.spend(os.path.basename(run_dir), name, budget):
        return name, "over budget"
    checkout = os.path.join(WORK, name)
    try:
        worktree(repo, name)
        track = track_of(run_dir)
        servers = {"ariadne": {"command": BINARY, "args": ["serve"]}} if track["mcp_tools"] else {}
        config = os.path.join(run_dir, "raw", f"mcp-{name}.json")
        with open(config, "w") as handle:
            json.dump({"mcpServers": servers}, handle)
        new_name = task["target"] + SUFFIX
        prompt = (OPENING + WORDINGS[track["wording"]] + CLOSING).format(
            repo=repo["name"], ref=repo["ref"], target=task["target"], file=task["file"],
            line=task["line"], new=new_name,
        )  # fmt: skip
        command = [
            "claude", "-p", prompt,
            "--model", tier,
            "--tools", TOOLS,
            "--allowedTools", TOOLS + (",mcp__ariadne" if track["mcp_tools"] else ""),
            "--permission-mode", "dontAsk",
            "--strict-mcp-config", "--mcp-config", config,
            "--setting-sources", "",
            "--disable-slash-commands",
            "--no-session-persistence",
            "--max-turns", str(harness.MAX_TURNS),
            "--output-format", "stream-json", "--verbose",
        ]  # fmt: skip
        env = dict(os.environ)
        hook_log = os.path.join(run_dir, "raw", f"hook-{name}.log")
        if arm == "hook-on":
            command += ["--settings", hook_settings(os.path.join(run_dir, "raw"))]
            env["EDIT_HOOK_LOG"] = hook_log
        start = time.perf_counter()
        with open(raw + ".tmp", "w") as out:
            try:
                code = subprocess.run(
                    command, cwd=checkout, stdin=subprocess.DEVNULL, stdout=out, env=env,
                    stderr=subprocess.DEVNULL, timeout=harness.RUN_TIMEOUT_SECONDS,
                ).returncode  # fmt: skip
            except subprocess.TimeoutExpired:
                code = "timeout"
        wall = time.perf_counter() - start
        hook = open(hook_log).read().split() if os.path.exists(hook_log) else []
        with open(raw + ".tmp") as stream, gzip.open(raw, "wt") as out:
            for line in stream:
                try:
                    event = harness.slim(json.loads(line))
                except json.JSONDecodeError:
                    continue
                if event is not None:
                    out.write(json.dumps(event, separators=(",", ":")) + "\n")
            out.write(json.dumps({"type": "harness", "exit": code, "wall_seconds": round(wall, 2)}) + "\n")
        os.remove(raw + ".tmp")
        diff = git(["diff", "--no-color", "-U0", "HEAD"], checkout, check=False).stdout
        summary = harness.summarise(raw) or {}
        summary.pop("answer_text", None)
        row = {
            "arm": arm,
            "task": task["id"],
            "repo": repo["name"],
            "tier": tier,
            "new_name": new_name,
            **judge(key, diff, new_name),
            "hook_ran": len(hook),
            "hook_spoke": hook.count("spoke"),
            "diff_lines": diff.count("\n"),
            **summary,
        }
        with open(result, "w") as handle:
            json.dump(row, handle, indent=1)
        with gzip.open(os.path.join(run_dir, "raw", name + ".diff.gz"), "wt") as handle:
            handle.write(diff)
        return name, f"exit {code}, {wall:.0f}s, missed {row['missed']}/{row['references']}, wrong {row['wrong']}"
    finally:
        discard(repo, checkout)
        for stray in (os.path.join(run_dir, "raw", f"mcp-{name}.json"), hook_log):
            if os.path.exists(stray):
                os.remove(stray)


def run(args):
    run_dir = os.path.join(harness.RESULTS, args.run_id)
    os.makedirs(os.path.join(run_dir, "raw"), exist_ok=True)
    track_of(run_dir, {"wording": args.wording, "mcp_tools": not args.no_tools})
    repos = {r["name"]: r for r in common.load_repos()}
    jobs = [
        (task, repos[task["repo"]], arm, tier)
        for task in edit_tasks()
        if not args.tasks or task["id"] in args.tasks
        for tier in (args.tiers or harness.MODEL_TIERS)
        for arm in (args.arms or ARMS)
    ]
    if args.limit:
        jobs = jobs[: args.limit]
    for task, repo, _, _ in jobs:
        common.ensure_checkout(repo)  # once each, before runs share the checkout
        sites(task, repo)  # the compiler index is read before anything runs
    with ThreadPoolExecutor(args.jobs) as pool:
        futures = [pool.submit(run_one, *job, run_dir, args.budget) for job in jobs]
        for done, future in enumerate(futures, 1):
            name, status = future.result()
            print(f"[{done}/{len(jobs)}] {name}: {status}", flush=True)
    for name in ("hook-settings.json", "hook.sh"):
        stray = os.path.join(run_dir, "raw", name)
        if os.path.exists(stray):
            os.remove(stray)


# --------------------------------------------------------------------------
# Reporting
# --------------------------------------------------------------------------
def rows(run_id):
    directory = os.path.join(harness.RESULTS, run_id, "raw")
    found = []
    for name in sorted(os.listdir(directory)):
        if name.endswith(".json") and "__" in name:
            with open(os.path.join(directory, name)) as handle:
                found.append(json.load(handle))
    return found


def pairs(found):
    """`(off, on)` for every task and tier that has both arms."""
    by = {(r["task"], r["tier"], r["arm"]): r for r in found}
    keys = sorted({(r["task"], r["tier"]) for r in found})
    return [
        (by[(task, tier, "hook-off")], by[(task, tier, "hook-on")])
        for task, tier in keys
        if (task, tier, "hook-off") in by and (task, tier, "hook-on") in by
    ]


def summary(found):
    out = {}
    for arm in ARMS:
        mine = [r for r in found if r["arm"] == arm]
        if not mine:
            continue
        out[arm] = {
            "runs": len(mine),
            "references": sum(r["references"] for r in mine),
            "missed": sum(r["missed"] for r in mine),
            "wrong": sum(r["wrong"] for r in mine),
            "runs_with_a_miss": sum(r["missed"] > 0 for r in mine),
            "runs_with_a_wrong_rename": sum(r["wrong"] > 0 for r in mine),
            "definition_not_renamed": sum(not r["definition_renamed"] for r in mine),
            "runs_where_the_hook_spoke": sum(r.get("hook_spoke", 0) > 0 for r in mine),
            "median_billed_tokens": int(harness.statistics.median(r.get("billed_tokens") or 0 for r in mine)),
            "median_turns": harness.statistics.median(r.get("turns") or 0 for r in mine),
        }
    return out


def report(args):
    found = rows(args.run_id)
    totals = summary(found)
    track = track_of(os.path.join(harness.RESULTS, args.run_id))
    tools = "with" if track["mcp_tools"] else "without"
    lines = [f"# Edit track, {args.run_id}", "", f"Wording `{track['wording']}`, {tools} Ariadne's MCP tools in both arms.", ""]
    lines += [
        "| Arm | Runs | References | Missed | Wrongly renamed | Runs with a miss | Median tokens | Median turns |",
        "|---|---|---|---|---|---|---|---|",
    ]
    for arm, t in totals.items():
        lines.append(
            f"| `{arm}` | {t['runs']} | {t['references']} | {t['missed']} | {t['wrong']} | "
            f"{t['runs_with_a_miss']} | {t['median_billed_tokens']:,} | {t['median_turns']} |"
        )
    lines += ["", "| Task | Tier | References | Missed off / on | Wrong off / on |", "|---|---|---|---|---|"]
    for off, on in pairs(found):
        lines.append(
            f"| {off['task']} | {off['tier']} | {off['references']} | "
            f"{off['missed']} / {on['missed']} | {off['wrong']} / {on['wrong']} |"
        )
    text = "\n".join(lines) + "\n"
    run_dir = os.path.join(harness.RESULTS, args.run_id)
    with open(os.path.join(run_dir, "report.md"), "w") as handle:
        handle.write(text)
    with open(os.path.join(run_dir, "runs.json"), "w") as handle:
        json.dump(found, handle, indent=1)
        handle.write("\n")
    print(text)


def rescore(args):
    """Judge the saved diffs of a run again, with the key as it now is."""
    repos = {r["name"]: r for r in common.load_repos()}
    by_id = {t["id"]: t for t in edit_tasks()}
    directory = os.path.join(harness.RESULTS, args.run_id, "raw")
    for row in rows(args.run_id):
        name = f"{row['arm']}__{row['task']}__{row['tier']}"
        with gzip.open(os.path.join(directory, name + ".diff.gz"), "rt") as handle:
            diff = handle.read()
        key = sites(by_id[row["task"]], repos[row["repo"]])
        row.update(judge(key, diff, row["new_name"]))
        with open(os.path.join(directory, name + ".json"), "w") as handle:
            json.dump(row, handle, indent=1)
    report(args)


def gate(args):
    """Fewer missed references with the hook on, over the paired runs."""
    paired = pairs(rows(args.run_id))
    if not paired:
        sys.exit(f"no paired runs in {args.run_id}")
    off = sum(a["missed"] for a, _ in paired)
    on = sum(b["missed"] for _, b in paired)
    wrong_off = sum(a["wrong"] for a, _ in paired)
    wrong_on = sum(b["wrong"] for _, b in paired)
    differences = [a["missed"] - b["missed"] for a, b in paired]
    p_value = harness.paired_permutation(differences)
    fewer = on < off
    track = track_of(os.path.join(harness.RESULTS, args.run_id))
    tools = "with" if track["mcp_tools"] else "without"
    print(f"Edit gate: hook on against hook off, {len(paired)} pairs in {args.run_id}")
    print(f"(wording `{track['wording']}`, {tools} Ariadne's MCP tools in both arms)\n")
    print("| Check | Result | Measured |\n|---|---|---|")
    print(
        f"| fewer missed references with the hook on | {'PASS' if fewer else 'FAIL'} | "
        f"{on} against {off} of {sum(a['references'] for a, _ in paired)} per arm; "
        f"fewer in {sum(d > 0 for d in differences)} pairs, more in {sum(d < 0 for d in differences)}, "
        f"p = {p_value:.4f} |"
    )
    print(f"\nWrongly renamed namesakes: {wrong_on} with the hook on, {wrong_off} with it off.")
    sys.exit(0 if fewer else 1)


def list_tasks(_args):
    repos = {r["name"]: r for r in common.load_repos()}
    for task in edit_tasks():
        key = sites(task, repos[task["repo"]])
        print(
            f"{task['id']:<28} {task['target']} @ {task['file']}:{task['line']}  "
            f"references {len(key['references'])}, namesakes {len(key['namesakes'])}, "
            f"unjudged {len(key['unjudged'])}, definitions {len(key['definition'])}"
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("tasks", help="list the tasks with their reference counts")
    p = sub.add_parser("run", help="run the agents")
    p.add_argument("--run-id", required=True)
    p.add_argument("--tasks", nargs="*")
    p.add_argument("--tiers", nargs="*")
    p.add_argument("--arms", nargs="*")
    p.add_argument("--jobs", type=int, default=2)
    p.add_argument("--limit", type=int)
    p.add_argument("--budget", type=int, default=650)
    p.add_argument("--wording", choices=sorted(WORDINGS), default="explicit", help="how the rename is asked for")
    p.add_argument("--no-tools", action="store_true", help="neither arm gets Ariadne's MCP tools")
    for name in ("report", "gate", "rescore"):
        p = sub.add_parser(name)
        p.add_argument("--run-id", required=True)
    args = parser.parse_args()
    commands = {"tasks": list_tasks, "run": run, "report": report, "gate": gate, "rescore": rescore}
    commands[args.command](args)


if __name__ == "__main__":
    main()
