#!/usr/bin/env python3
"""Does `ariadne check` list the tests a pull request had to change?

For each repository in repos.json, pinned to a commit, the most recent
squash-merged pull requests before the pin are replayed one at a time:

1. The base is the squashed commit's parent. A worktree is checked out at
   the base, with no index in it.
2. Only the pull request's non-test changes are applied on top.
3. `ariadne check --diff <base> --format json` is run on the worktree, as a
   CI job would: it indexes the base and the working tree, and lists
   `affected_tests`.
4. The targets are the test files that existed at the base and that the
   pull request modified. A target is found when a test of that file is
   listed.

Recall is targets found / targets, file by file, pooled over every pull
request of every repository. It is counted twice: from the tests found
through calls alone (`via: "call"`), and from those and the tests found
through imports (`via: "import"`) together.

A test file is what the runners find by default (`*.test.*`, `*.spec.*`,
or a file under `__tests__/`, with a JavaScript or TypeScript extension)
that declares a test (`it`, `test`, `describe`, …). A file under
`__tests__/` that declares none, such as a fixture, is not one: nothing in
it can be listed. A pull request is replayed when it modifies at least one
test file and at least one other JavaScript or TypeScript file.

    run.py run [--repo NAME] [--prs N] [--binary PATH]   # writes results/
    run.py report [--json FILE]

See README.md.
"""

import argparse
import datetime
import json
import os
import re
import resource
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
CACHE = os.path.join(HERE, ".cache")
RESULTS = os.path.join(HERE, "results")
DEFAULT_OUT = os.path.join(RESULTS, "affected-tests.json")

ECMA_EXTENSIONS = ("ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs")
# A call that declares a test, as Ariadne recognises one.
DECLARES_TEST = (
    r"(^|[^.[:alnum:]_$])(it|test|describe|suite|context|specify|fit|xit|xtest|fdescribe|xdescribe)"
    r"[[:space:]]*(\.[[:space:]]*[[:alnum:]_]+[[:space:]]*)*[(`]"
)
SQUASHED = re.compile(r"\(#(\d+)\)\s*$")
# Commits looked at, newest first, before giving up on finding enough.
MAX_SCAN = 3000


def git(repo, *args, binary=False, check=True):
    done = subprocess.run(
        ["git", "-C", repo, *args],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if check and done.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)}: {done.stderr.decode(errors='replace')}")
    return done.stdout if binary else done.stdout.decode(errors="replace")


def is_ecma(path):
    return path.rsplit(".", 1)[-1] in ECMA_EXTENSIONS and not path.endswith(".d.ts")


def named_as_test(path):
    """The runners' default pattern, as Ariadne applies it."""
    name = path.rsplit("/", 1)[-1]
    if "." not in name or name.rsplit(".", 1)[1] not in ECMA_EXTENSIONS:
        return False
    stem = name.rsplit(".", 1)[0]
    parts = stem.split(".")[1:]
    return "test" in parts or "spec" in parts or "/__tests__/" in "/" + path


def declaring_tests(repo, commit, paths):
    """Of `paths`, those that declare a test at `commit`."""
    found = set()
    paths = sorted(paths)
    for start in range(0, len(paths), 200):
        chunk = paths[start : start + 200]
        out = git(repo, "grep", "-l", "-E", DECLARES_TEST, commit, "--", *chunk, check=False)
        for line in out.splitlines():
            found.add(line.split(":", 1)[1] if line.startswith(commit + ":") else line)
    return found


def test_files_at(repo, commit):
    files = git(repo, "ls-tree", "-r", "--name-only", commit).splitlines()
    return declaring_tests(repo, commit, [f for f in files if named_as_test(f)])


def changes(repo, base, commit):
    """(status, old path, new path) of each file the commit changes."""
    out = git(repo, "diff", "--name-status", "-M", base, commit)
    rows = []
    for line in out.splitlines():
        parts = line.split("\t")
        status = parts[0][0]
        if status in "RC":
            rows.append((status, parts[1], parts[2]))
        else:
            rows.append((status, parts[1], parts[1]))
    return rows


def select(repo, pin, count):
    """The `count` most recent squash-merged pull requests before `pin`
    that modify a test file and another JavaScript or TypeScript file."""
    log = git(repo, "log", "--first-parent", f"-{MAX_SCAN}", "--format=%H %P%x09%s", pin)
    chosen = []
    for line in log.splitlines():
        hashes, _, subject = line.partition("\t")
        ids = hashes.split()
        match = SQUASHED.search(subject)
        if len(ids) != 2 or not match:
            continue
        commit, base = ids
        rows = changes(repo, base, commit)
        modified_tests = {
            old for status, old, new in rows if status in "MR" and named_as_test(old)
        }
        sources = [
            new
            for status, old, new in rows
            if is_ecma(new) and not named_as_test(old) and not named_as_test(new)
        ]
        if not modified_tests or not sources:
            continue
        targets = declaring_tests(repo, base, modified_tests)
        if not targets:
            continue
        chosen.append(
            {
                "pr": int(match.group(1)),
                "commit": commit,
                "base": base,
                "subject": subject,
                "targets": sorted(targets),
                "rows": rows,
            }
        )
        if len(chosen) == count:
            break
    return chosen


def checkout(spec):
    """The repository's clone, at its pin; cloned on first use."""
    path = os.path.join(CACHE, spec["name"])
    if not os.path.isdir(os.path.join(path, ".git")):
        os.makedirs(CACHE, exist_ok=True)
        subprocess.run(["git", "clone", "--quiet", spec["url"], path], check=True)
    if git(path, "cat-file", "-t", spec["commit"], check=False).strip() != "commit":
        git(path, "fetch", "--quiet", "origin", spec["commit"])
    return path


def worktree(repo, name):
    path = os.path.join(CACHE, f"{name}-worktree")
    if not os.path.isdir(path):
        git(repo, "worktree", "prune")
        git(repo, "worktree", "add", "--detach", "--force", path, "HEAD")
    return path


def apply_non_test_changes(repo, tree, pr):
    """Check the worktree out at the base and apply the pull request's
    changes to files that are not tests."""
    git(tree, "checkout", "--quiet", "--detach", "--force", pr["base"])
    git(tree, "clean", "-q", "-f", "-d", "-x")
    applied = 0
    for status, old, new in pr["rows"]:
        if named_as_test(old) or named_as_test(new):
            continue
        if status in "DR":
            target = os.path.join(tree, old)
            if os.path.lexists(target):
                os.remove(target)
        if status != "D":
            content = git(repo, "show", f"{pr['commit']}:{new}", binary=True)
            target = os.path.join(tree, new)
            os.makedirs(os.path.dirname(target), exist_ok=True)
            with open(target, "wb") as f:
                f.write(content)
        applied += 1
    return applied


def mentions(repo, base, test_file, touched):
    """Does the test file, as it was at the base, name any function the
    change touched? A target that names none cannot be reached by calls:
    its tests did not use the changed code before the pull request."""
    text = git(repo, "show", f"{base}:{test_file}", check=False)
    names = {t["name"] for t in touched}
    return any(re.search(r"(?<![\w$])" + re.escape(name) + r"(?![\w$])", text) for name in names)


def check(binary, tree, base):
    start = time.monotonic()
    done = subprocess.run(
        [binary, "check", "--path", tree, "--diff", base, "--format", "json", "--fail-on", "block"],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    seconds = time.monotonic() - start
    try:
        report = json.loads(done.stdout)
    except json.JSONDecodeError:
        sys.stderr.write(done.stderr.decode(errors="replace")[-2000:])
        raise
    return report, seconds


def run(args):
    with open(os.path.join(HERE, "repos.json")) as f:
        specs = json.load(f)["repos"]
    if args.repo:
        specs = [s for s in specs if s["name"] in args.repo.split(",")]
    version = subprocess.run([args.binary, "--version"], stdout=subprocess.PIPE, check=False)
    results = {
        "binary_version": version.stdout.decode().strip(),
        "date": datetime.date.today().isoformat(),
        "repos": [],
    }
    if args.repo and os.path.exists(args.json):
        # A run of some repositories replaces theirs and keeps the others'.
        with open(args.json) as f:
            earlier = json.load(f)
        results["repos"] = [r for r in earlier["repos"] if r["name"] not in args.repo.split(",")]
        results["peak_rss_mb"] = earlier.get("peak_rss_mb", 0)
    for spec in specs:
        repo = checkout(spec)
        count = args.prs or spec.get("prs", 20)
        prs = select(repo, spec["commit"], count)
        tests_at_pin = len(test_files_at(repo, spec["commit"]))
        print(f"{spec['name']}: {len(prs)} pull requests, {tests_at_pin} test files at the pin", flush=True)
        tree = worktree(repo, spec["name"])
        rows = []
        entry = {
            "name": spec["name"],
            "url": spec["url"],
            "commit": spec["commit"],
            "runner": spec["runner"],
            "pull_requests": rows,
        }
        results["repos"].append(entry)
        for pr in prs:
            applied = apply_non_test_changes(repo, tree, pr)
            report, seconds = check(args.binary, tree, pr["base"])
            listed = sorted({t["file"] for t in report["affected_tests"]})
            listed_by_call = sorted(
                {t["file"] for t in report["affected_tests"] if t.get("via", "call") == "call"}
            )
            found = [t for t in pr["targets"] if t in listed]
            found_by_call = [t for t in pr["targets"] if t in listed_by_call]
            # Each file found through imports alone, with its fewest imports.
            import_depth = {}
            for t in report["affected_tests"]:
                if t.get("via") == "import" and t["file"] not in listed_by_call:
                    depth = import_depth.get(t["file"], t["distance"])
                    import_depth[t["file"]] = min(depth, t["distance"])
            test_files = len(test_files_at(repo, pr["base"]))
            row = {
                "pr": pr["pr"],
                "commit": pr["commit"],
                "base": pr["base"],
                "subject": pr["subject"],
                "non_test_files_applied": applied,
                "targets": pr["targets"],
                "found": found,
                "found_by_call": found_by_call,
                "listed_files": listed,
                "listed_files_by_call": listed_by_call,
                "import_depth": import_depth,
                "affected_tests": len(report["affected_tests"]),
                "affected_tests_omitted": report["affected_tests_omitted"],
                "test_files_at_base": test_files,
                "share_selected": len(listed) / test_files if test_files else 0.0,
                "share_selected_by_call": len(listed_by_call) / test_files if test_files else 0.0,
                "seconds": round(seconds, 2),
                "verdict": report["verdict"],
                "findings": sorted({f["rule"] for f in report["findings"]}),
                "touched": sorted({(t["file"], t["name"]) for t in report["touched"]}),
                "missed_without_mention": [
                    t for t in pr["targets"] if t not in found and not mentions(repo, pr["base"], t, report["touched"])
                ],
            }
            rows.append(row)
            save(results, args.json)
            print(
                f"  #{row['pr']}: {len(found_by_call)}/{len(pr['targets'])} targets by calls, "
                f"{len(found)} with imports; {len(listed_by_call)} and {len(listed)} "
                f"of {test_files} test files listed, {row['seconds']:.1f} s, {row['verdict']}",
                flush=True,
            )
    save(results, args.json)
    print()
    print(summary(results))


def save(results, path):
    """Write the results so far, with the peak memory of any check run."""
    peak_kb = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    results["peak_rss_mb"] = max(results.get("peak_rss_mb", 0), round(peak_kb / 1024))
    results["repos"].sort(key=lambda r: r["name"])
    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    with open(path, "w") as f:
        json.dump(results, f, indent=1)
        f.write("\n")


def by_call(pr, key):
    """A row's figure from the tests found through calls alone. Rows written
    before tests said how they were found have only those."""
    return pr.get(key + "_by_call", pr[key])


def depth_caps(results, caps=(1, 2, 3)):
    """Pooled recall and median share selected when the tests found
    through imports are taken only up to so many imports from a changed
    file: what a consumer gives up for a smaller selection."""
    prs = [p for r in results["repos"] for p in r["pull_requests"] if "import_depth" in p]
    if not prs:
        return []
    targets = sum(len(p["targets"]) for p in prs)
    lines = [
        "",
        "| Tests found through imports, taken up to | Recall | Test files a PR selects (median) |",
        "|---|---|---|",
    ]
    for cap in caps + (None,):
        found = 0
        shares = []
        for p in prs:
            kept = set(p["listed_files_by_call"]) | {
                f for f, d in p["import_depth"].items() if cap is None or d <= cap
            }
            found += sum(1 for t in p["targets"] if t in kept)
            base = p["test_files_at_base"]
            shares.append(len(kept) / base if base else 0.0)
        label = "any depth" if cap is None else f"{cap} import{'s' if cap > 1 else ''}"
        lines.append(
            f"| {label} | {found}/{targets} = {found / targets:.1%} | {statistics.median(shares):.1%} |"
        )
    return lines


def summary(results):
    """The table the README quotes, recall and share selected each counted
    from the tests found through calls alone and from those and the tests
    found through imports. A missed target whose test file named none of
    the functions the change touched is counted apart: no call from its
    tests reached the changed code before the pull request (a test added
    for it, a route called over HTTP, a module-level value)."""
    lines = [
        "| Repository | Runner | Pull requests | Targets | Recall, calls | Recall, calls + imports "
        "| Missed, naming no changed function | Test files a PR selects (median), calls "
        "| Test files a PR selects (median), calls + imports | Time per check (median, max) |",
        "|---|---|---|---|---|---|---|---|---|---|",
    ]
    all_targets = all_found = all_by_call = all_unnamed = 0
    all_seconds, all_share, all_share_by_call = [], [], []
    for repo in results["repos"]:
        prs = repo["pull_requests"]
        if not prs:
            lines.append(f"| {repo['name']} | {repo['runner']} | 0 | | | | | | | |")
            continue
        targets = sum(len(p["targets"]) for p in prs)
        found = sum(len(p["found"]) for p in prs)
        found_by_call = sum(len(by_call(p, "found")) for p in prs)
        unnamed = sum(len(p.get("missed_without_mention", [])) for p in prs)
        all_targets += targets
        all_found += found
        all_by_call += found_by_call
        all_unnamed += unnamed
        seconds = [p["seconds"] for p in prs]
        all_seconds += seconds
        shares = [p["share_selected"] for p in prs]
        shares_by_call = [by_call(p, "share_selected") for p in prs]
        all_share += shares
        all_share_by_call += shares_by_call
        lines.append(
            f"| {repo['name']} | {repo['runner']} | {len(prs)} | {targets} | "
            f"{found_by_call}/{targets} = {found_by_call / targets:.1%} | "
            f"{found}/{targets} = {found / targets:.1%} | {unnamed} | "
            f"{statistics.median(shares_by_call):.1%} | {statistics.median(shares):.1%} | "
            f"{statistics.median(seconds):.1f} s, {max(seconds):.1f} s |"
        )
    if all_targets:
        lines.append(
            f"| **Pooled** | | {sum(len(r['pull_requests']) for r in results['repos'])} | "
            f"{all_targets} | {all_by_call}/{all_targets} = **{all_by_call / all_targets:.1%}** | "
            f"{all_found}/{all_targets} = **{all_found / all_targets:.1%}** | {all_unnamed} | "
            f"{statistics.median(all_share_by_call):.1%} | {statistics.median(all_share):.1%} | "
            f"{statistics.median(all_seconds):.1f} s, {max(all_seconds):.1f} s |"
        )
        named = all_targets - all_unnamed
        if named:
            lines.append("")
            lines.append(
                f"Of the {named} targets whose test file named a function the change touched, "
                f"{all_found} were found ({all_found / named:.1%})."
            )
    lines += depth_caps(results)
    with_parse_errors = sum(
        1 for r in results["repos"] for p in r["pull_requests"] if "parse-errors" in p["findings"]
    )
    total = sum(len(r["pull_requests"]) for r in results["repos"])
    lines.append("")
    lines.append(f"Pull requests with a parse-errors finding: {with_parse_errors} of {total}.")
    lines.append(
        f"Peak memory of a check: {results.get('peak_rss_mb', '?')} MB. Binary: {results['binary_version']}."
    )
    return "\n".join(lines)


def report(args):
    with open(args.json) as f:
        print(summary(json.load(f)))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    run_parser = sub.add_parser("run")
    run_parser.add_argument("--repo", help="comma-separated names from repos.json")
    run_parser.add_argument("--prs", type=int, help="pull requests per repository")
    run_parser.add_argument("--binary", default=os.path.join(ROOT, "target", "release", "ariadne"))
    run_parser.add_argument("--json", default=DEFAULT_OUT)
    report_parser = sub.add_parser("report")
    report_parser.add_argument("--json", default=DEFAULT_OUT)
    args = parser.parse_args()
    if args.command == "run":
        run(args)
    else:
        report(args)


if __name__ == "__main__":
    main()
