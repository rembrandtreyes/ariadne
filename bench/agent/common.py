"""Shared by the agent and scale benchmarks: pinned checkouts and timing."""

import json
import os
import subprocess
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
CACHE = os.path.join(HERE, ".cache")


def load_repos(names=None):
    with open(os.path.join(HERE, "repos.json")) as handle:
        repos = json.load(handle)["repos"]
    if names:
        wanted = set(names)
        repos = [r for r in repos if r["name"] in wanted or r["size"] in wanted]
    return repos


def checkout_path(repo):
    return os.path.join(CACHE, "repos", repo["name"])


def ensure_checkout(repo):
    """A shallow checkout of the pinned commit, with tracked files pristine."""
    path = checkout_path(repo)
    if not os.path.isdir(os.path.join(path, ".git")):
        os.makedirs(path, exist_ok=True)
        subprocess.run(["git", "init", "-q", path], check=True)
        subprocess.run(["git", "remote", "add", "origin", repo["url"]], cwd=path, check=True)
    head = subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=path, capture_output=True, text=True
    ).stdout.strip()
    if head != repo["commit"]:
        subprocess.run(
            ["git", "fetch", "-q", "--depth", "1", "origin", repo["commit"]], cwd=path, check=True
        )
        subprocess.run(["git", "checkout", "-q", "--force", repo["commit"]], cwd=path, check=True)
    return path


def tracked_files(path):
    out = subprocess.run(["git", "ls-files"], cwd=path, capture_output=True, text=True, check=True)
    return [line for line in out.stdout.split("\n") if line]


def timed(cmd, cwd=None, env=None, timeout=None):
    """Run a command; return (exit code, wall seconds, peak RSS in MB, stderr tail).

    The exit code is None when the command was killed at `timeout` seconds.
    """
    with tempfile.TemporaryFile() as err:
        start = time.perf_counter()
        proc = subprocess.Popen(cmd, cwd=cwd, env=env, stdout=subprocess.DEVNULL, stderr=err)
        while True:
            pid, status, usage = os.wait4(proc.pid, os.WNOHANG)
            if pid:
                break
            if timeout is not None and time.perf_counter() - start > timeout:
                proc.kill()
                _, status, usage = os.wait4(proc.pid, 0)
                status = None
                break
            time.sleep(0.002)
        wall = time.perf_counter() - start
        code = None if status is None else os.waitstatus_to_exitcode(status)
        proc.returncode = code if code is not None else -9
        err.seek(0)
        tail = err.read()[-2000:].decode(errors="replace")
    return code, wall, usage.ru_maxrss / 1024, tail
