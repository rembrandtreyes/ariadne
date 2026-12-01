#!/usr/bin/env python3
"""Headless-agent benchmark: what does an agent gain from a code-graph server?

    harness.py prepare            # checkouts, tools, one index per arm
    harness.py run --run-id R     # every arm x task x model tier, once
    harness.py report --run-id R  # scores, tables, statistics
    harness.py compare A B        # does run B reproduce run A?

Methodology, and the reasons behind each choice, are in README.md.
"""

import argparse
import collections
import concurrent.futures
import gzip
import json
import os
import random
import re
import statistics
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import common  # noqa: E402
import keys  # noqa: E402

RESULTS = os.path.join(common.HOME, "results")
TOOLS = os.path.join(common.CACHE, "tools")
# One ledger for every run, published or not, so the budget holds across
# both. A run on an unpublished repository is entered without its name.
LEDGER = os.path.join(HERE, "results", "ledger.json")
UNPUBLISHED = "a task on an unpublished repository"
BUILTIN_TOOLS = "Read,Grep,Glob,ToolSearch"
MAX_TURNS = 40
RUN_TIMEOUT_SECONDS = 900
MODEL_TIERS = ["haiku", "sonnet"]
STRUCTURAL = ("callers", "impact", "path", "tests")
SEED = 20261129

COMPILED_ONLY = " Count calls in source code only, not in comments or documentation examples."
QUESTIONS = {
    "callers": (
        "Which functions directly call the function `{target}` (defined in `{file}`)? "
        "List every calling function." + COMPILED_ONLY
    ),
    "impact": (
        "The signature of the function `{target}` (defined in `{file}`) is about to change. "
        "List every function that calls it directly, and every function that calls one of "
        "those callers." + COMPILED_ONLY
    ),
    "impact-transitive": (
        "The behaviour of the function `{target}` (defined in `{file}`) is about to change. "
        "List every function that can reach it: each function that calls it, directly or "
        "through any chain of calls." + COMPILED_ONLY
    ),
    "tests": (
        "Which test functions exercise the function `{target}` (defined in `{file}`), either "
        "by calling it directly or by calling a function that calls it? List the test "
        "functions only ({test_rule})." + COMPILED_ONLY
    ),
    "path": (
        "Find a chain of direct calls leading from the function `{source}` (defined in "
        "`{source_file}`) to the function `{target}` (defined in `{file}`). List the functions "
        "of the chain in order, starting with `{source}` and ending with `{target}`."
    ),
    "string": "Which file contains the exact text `{needle}`?",
}
# Callers outside the tests: a test's calls sit in anonymous callbacks with
# no function name to list.
OUTSIDE_TESTS = (
    " Leave out test code: files named `*.test.*` or `*.spec.*`, and anything under a "
    "`__tests__`, `e2e`, `test` or `tests` directory."
)
TEST_RULE = {
    "rust": "functions marked `#[test]`",
    "python": "functions whose name starts with `test`, in test modules",
}
# The typed track names the attribute forms; the first wording was read
# literally by one model on a repository whose tests use `#[tokio::test]`.
TEST_RULE_TYPED = {
    "rust": (
        "functions carrying a test attribute, such as `#[test]`, `#[tokio::test]` or the "
        "crate's own `#[crate::test]`"
    ),
}
PROMPT = (
    "You are answering a question about the code in the current directory, a checkout of "
    "{repo} at {ref}. Do not modify anything.\n\n{question}\n\n"
    "Reply with JSON only, no prose and no code fence: {{\"answer\": [...]}} where each item is "
    "{item}. Paths are relative to the repository root."
)
ITEM = {
    "string": '{"file": "<path>"}',
    "default": '{"file": "<path>", "name": "<function name>"}',
}


def load_json(name, directory=HERE):
    with open(os.path.join(directory, name)) as handle:
        return json.load(handle)


def arms(selected=None):
    every = load_json("arms.json")["arms"]
    return [a for a in every if not selected or a["name"] in selected]


def tasks(selected=None):
    every = load_json("tasks.json", common.HOME)["tasks"]
    return [t for t in every if not selected or t["id"] in selected or t["repo"] in selected]


def expand(value, context):
    if isinstance(value, str):
        for key, replacement in context.items():
            value = value.replace("{" + key + "}", replacement)
        return value
    if isinstance(value, list):
        return [expand(v, context) for v in value]
    if isinstance(value, dict):
        return {k: expand(v, context) for k, v in value.items()}
    return value


def context_for(checkout):
    return {
        "root": common.ROOT,
        "tools": TOOLS,
        "checkout": checkout,
        "home": os.path.join(common.CACHE, "home"),
    }


# --------------------------------------------------------------------------
# prepare
# --------------------------------------------------------------------------


def ensure_tools():
    packages = sorted({p for arm in arms() for p in arm.get("npm", [])})
    stamp = os.path.join(TOOLS, ".installed")
    wanted = "\n".join(packages)
    if os.path.exists(stamp) and open(stamp).read() == wanted:
        return
    os.makedirs(TOOLS, exist_ok=True)
    subprocess.run(
        ["npm", "install", "--no-audit", "--no-fund", "--silent", "--prefix", TOOLS, *packages],
        check=True,
    )
    with open(stamp, "w") as handle:
        handle.write(wanted)


def hide_indexes(checkout):
    """Keep every arm's index out of the other arms' file searches."""
    exclude = os.path.join(checkout, ".git", "info", "exclude")
    wanted = [".ariadne.db*", ".codegraph/", ".codebase-memory/", ".cbm/"]
    have = open(exclude).read().split("\n") if os.path.exists(exclude) else []
    missing = [line for line in wanted if line not in have]
    if missing:
        os.makedirs(os.path.dirname(exclude), exist_ok=True)
        with open(exclude, "a") as handle:
            handle.write("\n".join(missing) + "\n")


def prepare(args):
    ensure_tools()
    os.makedirs(os.path.join(common.CACHE, "home"), exist_ok=True)
    log_path = os.path.join(common.CACHE, "index-log.json")
    log = json.load(open(log_path)) if os.path.exists(log_path) else {}
    for repo in common.load_repos(args.repos):
        checkout = common.ensure_checkout(repo)
        hide_indexes(checkout)
        for arm in arms(args.arms):
            steps = arm.get("index")
            key = f"{arm['name']}:{repo['name']}:{repo['commit'][:12]}"
            context = context_for(checkout)
            built = os.path.exists(expand(arm.get("artifact", "{checkout}"), context))
            if not steps or (key in log and log[key]["exit"] == 0 and built and not args.force):
                continue
            env = indexer_env(expand(arm.get("index_env", {}), context))
            total, code, peak, tail = 0.0, 0, 0, ""
            for step in expand(steps, context):
                code, wall, rss, tail = common.timed(
                    step, cwd=checkout, env=env, timeout=args.index_timeout
                )
                total += wall
                peak = max(peak, rss or 0)
                if code != 0:
                    break
            log[key] = {
                "exit": code,
                "seconds": round(total, 1),
                "peak_rss_mb": round(peak),
                "stderr_tail": "" if code == 0 else tail[-600:],
            }
            print(f"index {key}: exit {code}, {total:.1f}s, {peak:.0f} MB", flush=True)
            with open(log_path, "w") as handle:
                json.dump(log, handle, indent=2, sort_keys=True)
    return log


# --------------------------------------------------------------------------
# run
# --------------------------------------------------------------------------

_ledger_lock = threading.Lock()


def spend(run_id, label, budget):
    """Count one headless run against the shared budget; refuse past it."""
    with _ledger_lock:
        ledger = json.load(open(LEDGER)) if os.path.exists(LEDGER) else {"runs": []}
        if len(ledger["runs"]) >= budget:
            return False
        ledger["runs"].append({"run": run_id, "what": UNPUBLISHED if common.PRIVATE else label})
        os.makedirs(os.path.dirname(LEDGER), exist_ok=True)
        with open(LEDGER, "w") as handle:
            json.dump(ledger, handle, indent=1)
            handle.write("\n")
        return True


def prompt_for(task, repo):
    kind = task["type"]
    fields = dict(task)
    typed = task.get("track") in ("typed", "hard", "fresh")
    rules = TEST_RULE_TYPED if typed else TEST_RULE
    fields["test_rule"] = rules.get(repo["language"], "")
    if "line" in task:
        # Several definitions share the name: say which one.
        fields["file"] = f"{task['file']}` at line `{task['line']}"
    form = "impact-transitive" if kind == "impact" and typed else kind
    question = QUESTIONS[form].format(**fields)
    if task.get("scope") == "outside-tests":
        question += OUTSIDE_TESTS
    return PROMPT.format(
        repo=repo["name"],
        ref=repo["ref"],
        question=question,
        item=ITEM.get(kind, ITEM["default"]),
    )


# Where an offline tool's network requests go: a port nothing listens on.
CLOSED_PORT = "http://127.0.0.1:9"
OFFLINE_ENV = {
    **{name: CLOSED_PORT for name in ("HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy")},
    "NO_PROXY": "",
    "no_proxy": "",
}


def indexer_env(index_env):
    """An indexer's environment: this process's, its arm's, and offline when asked."""
    return dict(os.environ, **index_env, **(OFFLINE_ENV if common.OFFLINE else {}))


def mcp_config(arm, checkout, directory):
    servers = expand(arm.get("mcp", {}), context_for(checkout))
    if common.OFFLINE:
        for server in servers.values():
            server["env"] = {**server.get("env", {}), **OFFLINE_ENV}
    path = os.path.join(directory, f"mcp-{arm['name']}.json")
    with open(path, "w") as handle:
        json.dump({"mcpServers": servers}, handle)
    return path, sorted(servers)


def run_one(arm, task, tier, repo, run_dir, budget):
    name = f"{arm['name']}__{task['id']}__{tier}"
    raw = os.path.join(run_dir, "raw", name + ".jsonl.gz")
    if os.path.exists(raw) and summarise(raw) is not None:
        return name, "kept"
    checkout = common.checkout_path(repo)
    config, servers = mcp_config(arm, checkout, os.path.join(run_dir, "raw"))
    allowed = ",".join([BUILTIN_TOOLS, *[f"mcp__{s}" for s in servers]])
    command = [
        "claude", "-p", prompt_for(task, repo),
        "--model", tier,
        "--tools", BUILTIN_TOOLS,
        "--allowedTools", allowed,
        "--permission-mode", "dontAsk",
        "--strict-mcp-config", "--mcp-config", config,
        "--setting-sources", "",
        "--disable-slash-commands",
        "--no-session-persistence",
        "--max-turns", str(MAX_TURNS),
        "--output-format", "stream-json", "--verbose",
    ]  # fmt: skip
    if not spend(os.path.basename(run_dir), name, budget):
        return name, "over budget"
    # The agent keeps its own environment; a server's variables travel in
    # its MCP config.
    start = time.perf_counter()
    with open(raw + ".tmp", "w") as out, open(raw + ".err", "w") as err:
        try:
            code = subprocess.run(
                command, cwd=checkout, stdin=subprocess.DEVNULL, stdout=out, stderr=err,
                timeout=RUN_TIMEOUT_SECONDS,
            ).returncode  # fmt: skip
        except subprocess.TimeoutExpired:
            code = "timeout"
    wall = time.perf_counter() - start
    with open(raw + ".tmp") as stream, gzip.open(raw + ".part", "wt") as out:
        for line in stream:
            try:
                event = slim(json.loads(line))
            except json.JSONDecodeError:
                continue
            if event is not None:
                out.write(json.dumps(event, separators=(",", ":")) + "\n")
        out.write(json.dumps({"type": "harness", "exit": code, "wall_seconds": round(wall, 2)}) + "\n")
    os.remove(raw + ".tmp")
    os.replace(raw + ".part", raw)
    if os.path.getsize(raw + ".err") == 0:
        os.remove(raw + ".err")
    return name, f"exit {code}, {wall:.0f}s"


RESULT_FIELDS = (
    "subtype", "is_error", "result", "num_turns", "duration_ms", "duration_api_ms",
    "total_cost_usd", "usage", "stop_reason", "permission_denials",
)  # fmt: skip
TOKEN_FIELDS = (
    "input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens",
)  # fmt: skip
TOOL_RESULT_LIMIT = 4000


def clip(text):
    if len(text) <= TOOL_RESULT_LIMIT:
        return text
    return text[:TOOL_RESULT_LIMIT] + f"\n[... {len(text) - TOOL_RESULT_LIMIT} more characters]"


def slim(event):
    """What a reader needs to follow a run: messages, tool calls, the result.

    The CLI's stream also carries token-by-token deltas, process statistics,
    session ids and machine paths; none of that is kept.
    """
    kind = event.get("type")
    if kind == "system" and event.get("subtype") == "init":
        return {
            "type": "system",
            "subtype": "init",
            "model": event.get("model"),
            "claude_code_version": event.get("claude_code_version"),
            "tools": event.get("tools", []),
            "mcp_servers": [
                {"name": s.get("name"), "status": s.get("status")}
                for s in event.get("mcp_servers", [])
            ],
        }
    if kind == "assistant":
        blocks = []
        for block in event.get("message", {}).get("content", []):
            if block.get("type") == "text":
                blocks.append({"type": "text", "text": block.get("text", "")})
            elif block.get("type") == "tool_use":
                blocks.append(
                    {"type": "tool_use", "name": block.get("name"), "input": block.get("input")}
                )
            elif block.get("type") == "thinking":
                blocks.append({"type": "thinking", "characters": len(block.get("thinking", ""))})
        usage = event.get("message", {}).get("usage", {})
        return {
            "type": "assistant",
            "message": {
                "content": blocks,
                "usage": {k: usage[k] for k in TOKEN_FIELDS if k in usage},
            },
        }
    if kind == "user":
        blocks = []
        content = event.get("message", {}).get("content", [])
        for block in content if isinstance(content, list) else []:
            if block.get("type") != "tool_result":
                continue
            body = block.get("content")
            if isinstance(body, list):
                body = "\n".join(part.get("text", "") for part in body if isinstance(part, dict))
            blocks.append(
                {
                    "type": "tool_result",
                    "is_error": bool(block.get("is_error")),
                    "content": clip(str(body or "")),
                }
            )
        return {"type": "user", "message": {"content": blocks}}
    if kind == "result":
        kept = {k: event[k] for k in RESULT_FIELDS if k in event}
        usage = kept.get("usage", {})
        kept["usage"] = {k: usage[k] for k in TOKEN_FIELDS if k in usage}
        kept["models"] = sorted(event.get("modelUsage", {}))
        return {"type": "result", **kept}
    return None


def run(args):
    run_dir = os.path.join(RESULTS, args.run_id)
    os.makedirs(os.path.join(run_dir, "raw"), exist_ok=True)
    repos = {r["name"]: r for r in common.load_repos()}
    jobs = [
        (arm, task, tier, repos[task["repo"]])
        for task in tasks(args.tasks)
        if task["type"] in STRUCTURAL or not args.structural_only
        for arm in arms(args.arms)
        for tier in (args.tiers or MODEL_TIERS)
    ]
    random.Random(SEED).shuffle(jobs)  # no arm runs first, or all at once
    if args.limit:
        jobs = jobs[: args.limit]
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as pool:
        futures = [
            pool.submit(run_one, arm, task, tier, repo, run_dir, args.budget)
            for arm, task, tier, repo in jobs
        ]
        for done, future in enumerate(concurrent.futures.as_completed(futures), 1):
            name, status = future.result()
            print(f"[{done}/{len(jobs)}] {name}: {status}", flush=True)


# --------------------------------------------------------------------------
# score
# --------------------------------------------------------------------------


def summarise(raw):
    """One run's stream reduced to what the report needs; None if it never finished."""
    events = []
    with gzip.open(raw, "rt") as handle:
        for line in handle:
            line = line.strip()
            if line:
                try:
                    events.append(json.loads(line))
                except json.JSONDecodeError:
                    continue
    result = next((e for e in reversed(events) if e.get("type") == "result"), None)
    harness = next((e for e in reversed(events) if e.get("type") == "harness"), None)
    if result is None and harness is None:
        return None
    init = next((e for e in events if e.get("type") == "system" and e.get("subtype") == "init"), {})
    calls = collections.Counter()
    for event in events:
        if event.get("type") != "assistant":
            continue
        for block in event.get("message", {}).get("content", []):
            if block.get("type") == "tool_use":
                calls[block["name"]] += 1
    usage = (result or {}).get("usage", {})
    billed = sum(
        usage.get(k, 0)
        for k in ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens")
    )
    return {
        "finished": result is not None and not result.get("is_error", False),
        "stop": (result or {}).get("subtype") or f"harness:{(harness or {}).get('exit')}",
        "answer_text": (result or {}).get("result") or "",
        "turns": (result or {}).get("num_turns"),
        "tool_calls": sum(calls.values()),
        "tool_calls_by_name": dict(calls),
        "graph_tool_calls": sum(n for name, n in calls.items() if name.startswith("mcp__")),
        "billed_tokens": billed,
        "usage": {k: v for k, v in usage.items() if isinstance(v, int)},
        "cost_usd": (result or {}).get("total_cost_usd"),
        "wall_seconds": (harness or {}).get("wall_seconds"),
        "model": init.get("model"),
        "tools_offered": len(init.get("tools", [])),
        "mcp_servers": [s.get("name") + ":" + str(s.get("status")) for s in init.get("mcp_servers", [])],
    }


def parse_answer(text):
    text = text.strip()
    if text.startswith("```"):
        text = re.sub(r"^```[a-zA-Z]*\n?|```$", "", text).strip()
    for candidate in (text, text[text.find("{") : text.rfind("}") + 1]):
        try:
            value = json.loads(candidate)
        except (json.JSONDecodeError, ValueError):
            continue
        if isinstance(value, dict) and isinstance(value.get("answer"), list):
            return [item for item in value["answer"] if isinstance(item, dict)]
    return None


def normal(item, with_name=True):
    path = str(item.get("file", "")).strip().lstrip("./")
    if not with_name:
        return (path,)
    name = re.split(r"::|\.|#", str(item.get("name", "")).strip())[-1]
    return (path, re.sub(r"\(.*$", "", name))


def score(task, answer, index):
    """Accuracy of one answer in [0, 1], and how it was judged."""
    if answer is None:
        return 0.0, "no parsable answer"
    kind = task["type"]
    if kind == "path":
        real = keys.chain_is_real(index, task, answer)
        return float(real), "chain is real" if real else "chain is not a chain of calls"
    with_name = kind != "string"
    want = {normal(item, with_name) for item in task["key"]}
    got = {normal(item, with_name) for item in answer}
    hit = len(want & got)
    if kind == "string":
        return float(hit == len(want) and len(got) == len(want)), f"{hit}/{len(want)} files"
    if not got or not hit:
        return 0.0, f"0/{len(want)} found, {len(got)} given"
    precision, recall = hit / len(got), hit / len(want)
    return 2 * precision * recall / (precision + recall), f"{hit}/{len(want)} found, {len(got)} given"


def collect(run_id):
    run_dir = os.path.join(RESULTS, run_id)
    repos = {r["name"]: r for r in common.load_repos()}
    indexes = {}
    rows = []
    for task in tasks():
        repo = repos[task["repo"]]
        for arm in arms():
            for tier in MODEL_TIERS:
                raw = os.path.join(run_dir, "raw", f"{arm['name']}__{task['id']}__{tier}.jsonl.gz")
                if not os.path.exists(raw):
                    continue
                summary = summarise(raw)
                if summary is None:
                    continue
                if task["type"] == "path" and repo["name"] not in indexes:
                    indexes[repo["name"]] = keys.load_index(repo)
                answer = parse_answer(summary.pop("answer_text"))
                value, why = score(task, answer, indexes.get(repo["name"]))
                rows.append(
                    {
                        "arm": arm["name"],
                        "task": task["id"],
                        "type": task["type"],
                        "track": task.get("track", "unique"),
                        "repo": repo["name"],
                        "size": repo["size"],
                        "tier": tier,
                        "score": round(value, 4),
                        "judged": why,
                        "answer": answer,
                        **summary,
                    }
                )
    return rows


# --------------------------------------------------------------------------
# statistics
# --------------------------------------------------------------------------


def mean(values):
    return sum(values) / len(values) if values else None


def bootstrap_interval(values, seed=SEED, draws=10_000):
    """95% percentile interval of the mean."""
    if not values:
        return None
    rng = random.Random(seed)
    n = len(values)
    means = sorted(sum(rng.choice(values) for _ in range(n)) / n for _ in range(draws))
    return means[int(0.025 * draws)], means[int(0.975 * draws) - 1]


# The gate as its owner restated it on 2026-11-29; see README.md.
ACCURACY_MARGIN = 0.02
TOKEN_SHARE_LIMIT = 0.60


def not_less_accurate(differences):
    """Is the arm no less accurate than grep-only? `(passed, detail)`.

    Two things must hold over the paired score differences: their mean is
    not below zero, and the lower end of its 95% bootstrap interval is no
    more than `ACCURACY_MARGIN` below zero.
    """
    low, high = bootstrap_interval(differences)
    passed = mean(differences) >= 0 and low >= -ACCURACY_MARGIN
    return passed, f"mean difference {mean(differences):+.3f}, 95% interval {low:+.3f} to {high:+.3f}"


def token_share(ratios):
    """Does the arm use at most `TOKEN_SHARE_LIMIT` of grep-only's tokens?

    `ratios` holds, per pair, the arm's billed tokens over grep-only's; the
    check is on their median. `(passed, detail)`.
    """
    middle = statistics.median(ratios)
    lower = sum(r < 1 for r in ratios)
    return (
        middle <= TOKEN_SHARE_LIMIT,
        f"median {middle:.0%} of grep-only's over {len(ratios)} pairs; lower in {lower}",
    )


def paired_permutation(differences, seed=SEED, draws=200_000):
    """Two-sided sign-flip test of mean(differences) == 0.

    Exact when there are at most 16 pairs, otherwise Monte Carlo with a
    fixed seed. Zero differences stay in: they count against an effect.
    """
    n = len(differences)
    if n == 0:
        return None
    observed = abs(sum(differences))
    if observed == 0:
        return 1.0
    if n <= 16:
        extreme = 0
        for mask in range(1 << n):
            total = sum(d if mask >> i & 1 else -d for i, d in enumerate(differences))
            extreme += abs(total) >= observed - 1e-12
        return extreme / (1 << n)
    rng = random.Random(seed)
    extreme = 0
    for _ in range(draws):
        total = sum(d if rng.random() < 0.5 else -d for d in differences)
        extreme += abs(total) >= observed - 1e-12
    return (extreme + 1) / (draws + 1)


def summarise_arm(rows):
    structural = [r["score"] for r in rows if r["type"] in STRUCTURAL]
    control = [r["score"] for r in rows if r["type"] == "string"]
    median = lambda key: statistics.median([r[key] for r in rows if r.get(key) is not None] or [0])  # noqa: E731
    interval = bootstrap_interval(structural)
    return {
        "runs": len(rows),
        "unfinished": sum(not r["finished"] for r in rows),
        "structural_accuracy": round(mean(structural), 4) if structural else None,
        "structural_interval": [round(x, 4) for x in interval] if interval else None,
        "control_accuracy": round(mean(control), 4) if control else None,
        "median_billed_tokens": int(median("billed_tokens")),
        "median_tool_calls": median("tool_calls"),
        "median_turns": median("turns"),
        "median_wall_seconds": median("wall_seconds"),
        "total_cost_usd": round(sum(r["cost_usd"] or 0 for r in rows), 2),
    }


def analyse(rows):
    by_arm = collections.defaultdict(list)
    for row in rows:
        by_arm[row["arm"]].append(row)
    report = {"arms": {}, "by_size": {}, "by_track": {}, "versus_grep": {}}
    for arm, arm_rows in by_arm.items():
        report["arms"][arm] = summarise_arm(arm_rows)
        for track in ("unique", "typed"):
            tracked = [r for r in arm_rows if r["track"] == track]
            if tracked:
                report["by_track"].setdefault(track, {})[arm] = summarise_arm(tracked)
        for size in ("small", "medium", "large"):
            sized = [r for r in arm_rows if r["size"] == size]
            if sized:
                report["by_size"].setdefault(size, {})[arm] = summarise_arm(sized)
    baseline = {(r["task"], r["tier"]): r for r in by_arm.get("grep", [])}
    for arm, arm_rows in by_arm.items():
        if arm == "grep":
            continue
        pairs = [
            (r, baseline[(r["task"], r["tier"])])
            for r in arm_rows
            if r["type"] in STRUCTURAL and (r["task"], r["tier"]) in baseline
        ]
        differences = [a["score"] - b["score"] for a, b in pairs]
        tokens = {}
        for size in ("small", "medium", "large"):
            ours = [a["billed_tokens"] for a, _b in pairs if a["size"] == size]
            theirs = [b["billed_tokens"] for a, b in pairs if a["size"] == size]
            if ours:
                tokens[size] = {
                    "median_billed_tokens": int(statistics.median(ours)),
                    "grep_median_billed_tokens": int(statistics.median(theirs)),
                }
        report["versus_grep"][arm] = {
            "pairs": len(pairs),
            "mean_difference": round(mean(differences), 4) if differences else None,
            "wins": sum(d > 1e-9 for d in differences),
            "losses": sum(d < -1e-9 for d in differences),
            "p_value": paired_permutation(differences),
            "structural_tokens": tokens,
        }
    return report


def render(run_id, rows, analysis):
    lines = [f"# Agent benchmark: run `{run_id}`", ""]
    lines += [
        "Structural accuracy is the mean score over the callers, impact, call-path and tests "
        "tasks; the interval is a 95% bootstrap interval. Tokens are billed tokens per run.",
        "",
        "| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | "
        "Median tool calls | Median turns | Median seconds | Unfinished |",
        "|---|---|---|---|---|---|---|---|---|---|",
    ]

    def number(value, spec):
        return "n/a" if value is None else format(value, spec)

    def row(name, s):
        interval = s["structural_interval"]
        between = "n/a" if interval is None else f"{interval[0]:.3f} – {interval[1]:.3f}"
        return (
            f"| {name} | {s['runs']} | {number(s['structural_accuracy'], '.3f')} | "
            f"{between} | {number(s['control_accuracy'], '.2f')} | "
            f"{s['median_billed_tokens']:,} | {s['median_tool_calls']:g} | {s['median_turns']:g} | "
            f"{s['median_wall_seconds']:.0f} | {s['unfinished']} |"
        )

    for arm, summary in analysis["arms"].items():
        lines.append(row(arm, summary))
    for size, per_arm in analysis["by_size"].items():
        lines += ["", f"## {size.capitalize()} repository", "", lines[4], lines[5]]
        for arm, summary in per_arm.items():
            lines.append(row(arm, summary))
    titles = {
        "unique": "Tasks on uniquely named functions (keys from text)",
        "typed": "Tasks on colliding names (keys from the compiler)",
    }
    for track, per_arm in analysis["by_track"].items():
        lines += ["", f"## {titles[track]}", "", lines[4], lines[5]]
        for arm, summary in per_arm.items():
            lines.append(row(arm, summary))
    lines += [
        "",
        "## Against grep-only, structural tasks",
        "",
        "Paired by task and model tier; two-sided sign-flip permutation test.",
        "",
        "| Arm | Pairs | Mean score difference | Better / worse | p | Median tokens, medium "
        "(arm / grep) | Median tokens, large (arm / grep) |",
        "|---|---|---|---|---|---|---|",
    ]
    for arm, v in analysis["versus_grep"].items():
        cell = lambda size: (  # noqa: E731
            f"{v['structural_tokens'][size]['median_billed_tokens']:,} / "
            f"{v['structural_tokens'][size]['grep_median_billed_tokens']:,}"
            if size in v["structural_tokens"]
            else "n/a"
        )
        lines.append(
            f"| {arm} | {v['pairs']} | {number(v['mean_difference'], '+.3f')} | "
            f"{v['wins']} / {v['losses']} | {number(v['p_value'], '.4f')} | "
            f"{cell('medium')} | {cell('large')} |"
        )
    lines += ["", "## Every run", "", "| Task | Tier | Arm | Score | Judged | Tokens | Tool calls | Turns | Stop |", "|---|---|---|---|---|---|---|---|---|"]
    for r in sorted(rows, key=lambda r: (r["task"], r["tier"], r["arm"])):
        lines.append(
            f"| {r['task']} | {r['tier']} | {r['arm']} | {r['score']:.2f} | {r['judged']} | "
            f"{r['billed_tokens']:,} | {r['tool_calls']} | {r['turns']} | {r['stop']} |"
        )
    return "\n".join(lines) + "\n"


def report(args):
    rows = collect(args.run_id)
    if not rows:
        sys.exit(f"no finished runs under results/{args.run_id}")
    analysis = analyse(rows)
    run_dir = os.path.join(RESULTS, args.run_id)
    with open(os.path.join(run_dir, "runs.json"), "w") as handle:
        json.dump(rows, handle, indent=1)
        handle.write("\n")
    with open(os.path.join(run_dir, "report.json"), "w") as handle:
        json.dump(analysis, handle, indent=2)
        handle.write("\n")
    text = render(args.run_id, rows, analysis)
    with open(os.path.join(run_dir, "report.md"), "w") as handle:
        handle.write(text)
    print(text.split("## Every run")[0])
    return analysis


def compare(args):
    """Run B reproduces run A when each arm's mean lands in A's interval."""
    first = analyse(collect(args.first))
    second = analyse(collect(args.second))
    failed = False
    print(f"| Arm | {args.first} | 95% interval | {args.second} | Reproduces |")
    print("|---|---|---|---|---|")
    for arm, a in first["arms"].items():
        b = second["arms"].get(arm)
        if b is None:
            print(f"| {arm} | {a['structural_accuracy']:.3f} | | missing | no |")
            failed = True
            continue
        low, high = a["structural_interval"]
        inside = low - 1e-9 <= b["structural_accuracy"] <= high + 1e-9
        failed |= not inside
        print(
            f"| {arm} | {a['structural_accuracy']:.3f} | {low:.3f} – {high:.3f} | "
            f"{b['structural_accuracy']:.3f} | {'yes' if inside else 'no'} |"
        )
    sys.exit(1 if failed else 0)


def tool_surface(arm, checkout):
    """Tools the arm's server lists, and their size on the wire."""
    (name, server), = expand(arm["mcp"], context_for(checkout)).items()
    env = dict(os.environ, **server.get("env", {}))
    proc = subprocess.Popen(
        [server["command"], *server.get("args", [])],
        cwd=checkout, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL, text=True,
    )  # fmt: skip
    messages = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "ariadne-bench", "version": "1"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
    ]  # fmt: skip
    try:
        for message in messages:
            proc.stdin.write(json.dumps(message) + "\n")
        proc.stdin.flush()
        for line in proc.stdout:
            reply = json.loads(line)
            if reply.get("id") == 2:
                listed = reply["result"]["tools"]
                return len(listed), len(json.dumps(listed, separators=(",", ":")))
    finally:
        proc.kill()
    raise RuntimeError(f"{name} did not answer tools/list")


def gate(args):
    """Judge an arm against grep-only: is it better, at no more cost?

    A pair is a task and a tier. Each side's score for a pair is its mean
    over the runs named for it that hold the pair. See README.md, "The
    surface gate" and "Amendment after run 4".
    """
    def by_pair(run_ids, arm):
        found = collections.defaultdict(list)
        for run_id in run_ids:
            for r in collect(run_id):
                if r["arm"] == arm and r["type"] in STRUCTURAL:
                    found[(r["task"], r["tier"])].append(r)
        return found

    ours, baseline = by_pair(args.run, args.arm), by_pair(args.baseline, "grep")
    pairs = [(ours[key], baseline[key]) for key in ours if baseline[key]]
    if not pairs:
        sys.exit(f"no runs of `{args.arm}` in {', '.join(args.run)} to compare")
    score = lambda rows: mean([r["score"] for r in rows])  # noqa: E731
    differences = [score(mine) - score(grep) for mine, grep in pairs]
    p_value = paired_permutation(differences)
    accuracy = mean([score(mine) for mine, _ in pairs])
    grep_accuracy = mean([score(grep) for _, grep in pairs])
    superior = (
        "structural accuracy above grep-only, p < 0.05",
        mean(differences) > 0 and p_value < 0.05,
        f"{accuracy:.3f} against {grep_accuracy:.3f} over {len(pairs)} pairs; "
        f"mean difference {mean(differences):+.3f}, "
        f"{sum(d > 1e-9 for d in differences)} better, {sum(d < -1e-9 for d in differences)} worse, "
        f"p = {p_value:.4f}",
    )
    if args.criterion == "superior":
        checks = [superior]
    else:
        passed, detail = not_less_accurate(differences)
        checks = [(
            "structural accuracy not below grep-only",
            passed,
            f"{accuracy:.3f} against {grep_accuracy:.3f} over {len(pairs)} pairs; {detail}",
        )]  # fmt: skip
        tokens = lambda rows: mean([r["billed_tokens"] for r in rows])  # noqa: E731
        passed, detail = token_share([tokens(mine) / tokens(grep) for mine, grep in pairs])
        checks.append((f"billed tokens at most {TOKEN_SHARE_LIMIT:.0%} of grep-only's", passed, detail))
    for size in ("medium", "large"):
        mine = [r["billed_tokens"] for rows, _ in pairs for r in rows if r["size"] == size]
        theirs = [g["billed_tokens"] for _, grep in pairs for g in grep if g["size"] == size]
        if not mine:
            checks.append((f"median billed tokens no higher, {size}", False, "no runs"))
            continue
        ours_median, grep_median = statistics.median(mine), statistics.median(theirs)
        checks.append((
            f"median billed tokens no higher, {size}",
            ours_median <= grep_median,
            f"{int(ours_median):,} against {int(grep_median):,}",
        ))  # fmt: skip
    arm = next(a for a in arms() if a["name"] == args.arm)
    surveyed = (common.load_repos(["small"]) or common.load_repos())[0]
    count, size = tool_surface(arm, common.checkout_path(surveyed))
    checks.append(("at most 5 tools in at most 4 KB", count <= 5 and size <= 4000, f"{count} tools, {size:,} bytes"))

    print(
        f"Surface gate ({args.criterion}): `{args.arm}` in {', '.join(args.run)} "
        f"against grep-only in {', '.join(args.baseline)}\n"
    )
    print("| Check | Result | Measured |\n|---|---|---|")
    for name, passed, detail in checks:
        print(f"| {name} | {'PASS' if passed else 'FAIL'} | {detail} |")
    if args.criterion != "superior":
        name, passed, detail = superior
        print(
            f"\nThe check this one replaced, `{name}`, is "
            f"{'met' if passed else 'not met'}: {detail}."
        )
    sys.exit(0 if all(passed for _, passed, _ in checks) else 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("prepare", help="checkouts, tools and one index per arm")
    p.add_argument("--repos", nargs="*")
    p.add_argument("--arms", nargs="*")
    p.add_argument("--force", action="store_true", help="rebuild indexes that already exist")
    p.add_argument("--index-timeout", type=int, default=3600)
    p = sub.add_parser("run", help="run the agents")
    p.add_argument("--run-id", required=True)
    p.add_argument("--arms", nargs="*")
    p.add_argument("--tasks", nargs="*", help="task ids or repository names")
    p.add_argument("--tiers", nargs="*")
    p.add_argument("--jobs", type=int, default=3, help="agents running at once")
    p.add_argument("--limit", type=int, help="stop after this many runs")
    p.add_argument("--structural-only", action="store_true", help="leave the control tasks out")
    p.add_argument("--budget", type=int, default=650, help="headless runs allowed in total (400 until 2026-11-29)")
    p = sub.add_parser("report", help="score a run and write its report")
    p.add_argument("--run-id", required=True)
    p = sub.add_parser("compare", help="does the second run reproduce the first?")
    p.add_argument("first")
    p.add_argument("second")
    p = sub.add_parser("gate", help="is an arm better than grep-only at no more cost?")
    p.add_argument("--arm", required=True)
    p.add_argument("--run", nargs="+", required=True, help="runs holding the arm's results")
    p.add_argument("--baseline", nargs="+", required=True, help="runs holding grep-only's results")
    p.add_argument(
        "--criterion",
        choices=["superior", "not-lower"],
        default="superior",
        help="superior: more accurate than grep-only, p < 0.05. not-lower: the gate as "
        "restated, no less accurate at no more than 60%% of the tokens",
    )
    args = parser.parse_args()
    commands = {"prepare": prepare, "run": run, "report": report, "compare": compare, "gate": gate}
    commands[args.command](args)


if __name__ == "__main__":
    main()
