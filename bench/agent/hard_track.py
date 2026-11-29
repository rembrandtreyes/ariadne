#!/usr/bin/env python3
"""Rule 3 of the hard track's repository selection: the compiler index.

For repositories that passed `select_repos.py`, in ranking order: check out
the pinned commit, run `rust-analyzer scip .` with a 30-minute limit, and
record how it went in results/hard-track.json. A checkout is left with its
tracked files only.

    python3 bench/agent/hard_track.py index --repos owner/name [...]
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import common  # noqa: E402
import resolved  # noqa: E402

LOG = os.path.join(HERE, "results", "hard-track.json")
LIMIT_SECONDS = 30 * 60


def indexer():
    """The stable toolchain's rust-analyzer, the same binary for every
    repository. Through rustup's proxy, a repository that pins its own
    toolchain would be handed that toolchain's rust-analyzer, or none."""
    found = subprocess.run(
        ["rustup", "which", "--toolchain", "stable", "rust-analyzer"], capture_output=True, text=True
    )
    return found.stdout.strip() or "rust-analyzer"


def as_repo(entry):
    """A ranking entry in the shape of repos.json."""
    return {
        "name": entry["repo"].split("/")[1].lower(),
        "size": "small",
        "language": "rust",
        "url": f"https://github.com/{entry['repo']}",
        "ref": entry["commit"][:12],
        "commit": entry["commit"],
    }


def clean(checkout):
    """Remove what the indexer left behind: build output and lock files."""
    subprocess.run(["git", "clean", "-q", "-fdx"], cwd=checkout, check=False)
    subprocess.run(["git", "checkout", "-q", "--force", "HEAD"], cwd=checkout, check=False)


def index(entry):
    repo = as_repo(entry)
    out = resolved.scip_path(repo)
    if os.path.exists(out):
        return {"status": "built", "seconds": None, "bytes": os.path.getsize(out)}
    checkout = common.ensure_checkout(repo)
    start = time.perf_counter()
    try:
        done = subprocess.run(
            [indexer(), "scip", "."], cwd=checkout, capture_output=True, text=True,
            timeout=LIMIT_SECONDS,
        )  # fmt: skip
    except subprocess.TimeoutExpired:
        clean(checkout)
        return {"status": "not finished in 30 minutes", "seconds": LIMIT_SECONDS}
    seconds = round(time.perf_counter() - start)
    produced = os.path.join(checkout, "index.scip")
    if done.returncode != 0 or not os.path.exists(produced):
        # The first lines that say what went wrong, not the backtrace.
        lines = [
            line.strip()
            for line in (done.stderr + done.stdout).splitlines()
            if line.strip().startswith(("error", "Caused by", "failed", "referenced by"))
        ]
        clean(checkout)
        return {"status": "failed", "seconds": seconds, "error": " | ".join(lines[:4])[:400]}
    os.makedirs(os.path.dirname(out), exist_ok=True)
    shutil.move(produced, out)
    clean(checkout)
    return {"status": "built", "seconds": seconds, "bytes": os.path.getsize(out)}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("index", help="build the compiler index of some candidates")
    p.add_argument("--repos", nargs="+", required=True)
    args = parser.parse_args()

    with open(LOG) as handle:
        log = json.load(handle)
    entries = {e["repo"]: e for e in log["by_size"] if "skip" not in e}
    for name in args.repos:
        result = index(entries[name])
        print(name, result, flush=True)
        # Another process may have written meanwhile: re-read before saving.
        with open(LOG) as handle:
            log = json.load(handle)
        log.setdefault("by_index", {})[name] = result
        with open(LOG, "w") as handle:
            json.dump(log, handle, indent=1)
            handle.write("\n")


if __name__ == "__main__":
    main()
