#!/usr/bin/env python3
"""Rule 1 and 2 of the hard track's repository selection.

Goes down the pinned star ranking and, for each repository, counts tracked
source files from a blob-less clone. Prints, and writes to
results/hard-track.json, which repositories pass and why each other one is
skipped. Building the compiler index (rule 3) and proposing targets
(rule 4) follow for the ones that pass, in order.

    python3 bench/agent/select_repos.py [--limit N]
"""

import argparse
import concurrent.futures
import json
import os
import subprocess

HERE = os.path.dirname(os.path.abspath(__file__))
TREES = os.path.join(HERE, ".cache", "trees")
PINNED = {"rust-lang/rust", "BurntSushi/ripgrep", "sharkdp/fd", "tokio-rs/axum", "casey/just"}
SOURCE = (".rs", ".ts", ".tsx", ".js", ".py", ".go", ".c", ".cc", ".cpp", ".zig", ".swift", ".kt", ".java", ".dart")
MIN_RUST, MAX_RUST = 300, 1500


def tree(repo):
    """Tracked paths and head commit of the default branch, without blobs."""
    path = os.path.join(TREES, repo.replace("/", "__"))
    if not os.path.isdir(os.path.join(path, ".git")):
        done = subprocess.run(
            ["git", "clone", "-q", "--filter=blob:none", "--no-checkout", "--depth", "1",
             f"https://github.com/{repo}", path],
            capture_output=True, text=True, timeout=900,
        )  # fmt: skip
        if done.returncode != 0:
            return None, None, done.stderr.strip().splitlines()[-1:] or ["clone failed"]
    head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=path, capture_output=True, text=True).stdout.strip()
    listed = subprocess.run(
        ["git", "ls-tree", "-r", "--name-only", "HEAD"], cwd=path, capture_output=True, text=True, timeout=900
    )
    if listed.returncode != 0:
        return None, None, ["ls-tree failed"]
    return listed.stdout.splitlines(), head, None


def judge(row):
    rank, repo, stars = row
    entry = {"rank": rank, "repo": repo, "stars": stars}
    if repo in PINNED:
        return {**entry, "skip": "already pinned in this repository"}
    try:
        paths, head, error = tree(repo)
    except subprocess.TimeoutExpired:
        return {**entry, "skip": "could not be read within 15 minutes"}
    if error:
        return {**entry, "skip": f"could not be read: {error[0]}"}
    rust = sum(1 for p in paths if p.endswith(".rs"))
    source = sum(1 for p in paths if p.endswith(SOURCE))
    entry.update({"commit": head, "rust_files": rust, "source_files": source})
    if rust < MIN_RUST:
        return {**entry, "skip": f"{rust} .rs files, fewer than {MIN_RUST}"}
    if rust > MAX_RUST:
        return {**entry, "skip": f"{rust} .rs files, more than {MAX_RUST}"}
    if rust * 2 < source:
        return {**entry, "skip": f"{rust} of {source} source files are .rs, less than half"}
    return entry


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--limit", type=int, default=60, help="rows of the ranking to judge")
    args = parser.parse_args()
    with open(os.path.join(HERE, "ranking-rust-2026-11-29.json")) as handle:
        rows = json.load(handle)["rows"][: args.limit]
    os.makedirs(TREES, exist_ok=True)
    with concurrent.futures.ThreadPoolExecutor(6) as pool:
        judged = list(pool.map(judge, rows))
    for entry in judged:
        verdict = entry.get("skip") or f"passes: {entry['rust_files']} .rs files of {entry['source_files']}"
        print(f"{entry['rank']:>3}  {entry['repo']:<34} {verdict}")
    out = os.path.join(HERE, "results", "hard-track.json")
    with open(out, "w") as handle:
        json.dump({"by_size": judged}, handle, indent=1)
        handle.write("\n")


if __name__ == "__main__":
    main()
