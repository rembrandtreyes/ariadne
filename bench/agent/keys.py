#!/usr/bin/env python3
"""Answer keys for the agent benchmark, derived from source text alone.

No tool under test takes part. A repository is read into a list of function
definitions and, for each, the names it calls. A name that is defined
exactly once in the repository can be followed by text: every `name(` is a
call of that one definition. Tasks are only ever built on such names, so
their keys need no type resolution. See README.md, "Answer keys".

    keys.py propose  --repo axum            # candidate targets per task type
    keys.py key      --repo axum --task T   # the key of one task in tasks.json
    keys.py check                           # recompute every key, compare
"""

import argparse
import ast
import collections
import hashlib
import json
import os
import pickle
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import common  # noqa: E402

Function = collections.namedtuple("Function", "path name start end is_test is_method")

# --------------------------------------------------------------------------
# Reading a repository
# --------------------------------------------------------------------------

_RUST_SKIP = re.compile(
    r"""//[^\n]*                       # line comment
      | /\*.*?\*/                      # block comment
      | b?r(\#*)".*?"\1                # raw string
      | b?"(?:\\.|[^"\\])*"            # string
      | b?'(?:\\[^\n']{1,10}|[^\\'\n])'  # char literal, not a lifetime
    """,
    re.S | re.X,
)
_RUST_FN = re.compile(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)")
_RUST_CALL = re.compile(
    r"(?<![A-Za-z0-9_!])([A-Za-z_][A-Za-z0-9_]*)\s*(?:::\s*<[^;{}()]{0,200}?>\s*)?\("
)
# The run of attributes that ends at a function's qualifiers.
_RUST_ATTRIBUTES = re.compile(
    r"((?:#\[(?:[^\[\]]|\[[^\[\]]*\])*\]\s*)+)"
    r"(?:(?:pub(?:\s*\([^)]*\))?|async|const|unsafe|default|extern)\s+)*$"
)
_RUST_SELF = re.compile(r"\s*(?:&\s*(?:'\w+\s+)?)?(?:mut\s+)?self\b")
# A call is recorded with how its name was reached.
BARE, PATHED, DOTTED = "b:", "p:", "d:"
_RUST_TEST_ATTR = re.compile(r"#\[\s*(?:[A-Za-z_][A-Za-z0-9_]*::)*(?:test|rstest|test_case)\b")


def _blank(match):
    return re.sub(r"[^\n]", " ", match.group(0))


def read_rust(path, text):
    """Functions with a body and the names called in each."""
    code = _RUST_SKIP.sub(_blank, text)
    line_starts = [0]
    for i, ch in enumerate(code):
        if ch == "\n":
            line_starts.append(i + 1)

    def line_of(offset):
        lo, hi = 0, len(line_starts) - 1
        while lo < hi:
            mid = (lo + hi + 1) // 2
            if line_starts[mid] <= offset:
                lo = mid
            else:
                hi = mid - 1
        return lo + 1

    spans = []  # (body_start, body_end, name, is_test, def_offset)
    for match in _RUST_FN.finditer(code):
        pos = match.end()
        depth = 0
        body = None
        while pos < len(code):
            ch = code[pos]
            if ch in "([":
                depth += 1
            elif ch in ")]":
                depth -= 1
            elif ch == ";" and depth == 0:
                break
            elif ch == "{" and depth == 0:
                body = pos
                break
            pos += 1
        if body is None:
            continue
        level = 0
        end = body
        while end < len(code):
            ch = code[end]
            if ch == "{":
                level += 1
            elif ch == "}":
                level -= 1
                if level == 0:
                    break
            end += 1
        # Attributes sit just above the `fn`, each possibly on several lines.
        before = code[max(0, match.start() - 1200) : match.start()]
        attributes = _RUST_ATTRIBUTES.search(before)
        is_test = bool(attributes and _RUST_TEST_ATTR.search(attributes.group(1)))
        signature = code[match.end() : body]
        is_method = bool(_RUST_SELF.match(signature[signature.find("(") + 1 :]))
        spans.append((body, end, match.group(1), is_test, match.start(), is_method))

    functions = [
        Function(path, name, line_of(offset), line_of(end), is_test, is_method)
        for body, end, name, is_test, offset, is_method in spans
    ]
    calls = [set() for _ in spans]
    order = sorted(range(len(spans)), key=lambda i: spans[i][0])
    starts = [spans[i][0] for i in order]
    for match in _RUST_CALL.finditer(code):
        name = match.group(1)
        before = code[max(0, match.start() - 12) : match.start()].rstrip()
        if before.endswith("fn"):
            continue  # a nested definition, not a call
        offset = match.start()
        # Innermost function whose body holds the call.
        best = None
        lo, hi = 0, len(starts)
        while lo < hi:
            mid = (lo + hi) // 2
            if starts[mid] <= offset:
                lo = mid + 1
            else:
                hi = mid
        for k in range(lo - 1, -1, -1):
            i = order[k]
            if spans[i][0] <= offset <= spans[i][1]:
                best = i
                break
            if offset - spans[i][0] > 400_000:
                break
        if best is not None:
            # How the name is reached: `.name(`, `path::name(` or `name(`.
            if before.endswith("."):
                kind = DOTTED
            elif before.endswith("::"):
                kind = PATHED
            else:
                kind = BARE
            calls[best].add(kind + name)
    return functions, calls


def read_python(path, text):
    try:
        tree = ast.parse(text)
    except (SyntaxError, ValueError, RecursionError):
        return [], []
    base = os.path.basename(path)
    in_tests = "/tests/" in "/" + path or base.startswith("test_") or base == "tests.py"
    functions, calls = [], []

    def visit(node, owner, in_class):
        for child in ast.iter_child_nodes(node):
            if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef)):
                functions.append(
                    Function(
                        path,
                        child.name,
                        child.lineno,
                        child.end_lineno,
                        in_tests and child.name.startswith("test"),
                        in_class,
                    )
                )
                calls.append(set())
                visit(child, len(functions) - 1, False)
                continue
            if isinstance(child, ast.ClassDef):
                visit(child, owner, True)
                continue
            if isinstance(child, ast.Call) and owner is not None:
                func = child.func
                if isinstance(func, ast.Name):
                    calls[owner].add(BARE + func.id)
                elif isinstance(func, ast.Attribute):
                    calls[owner].add(DOTTED + func.attr)
            visit(child, owner, in_class)

    visit(tree, None, False)
    return functions, calls


READERS = {".rs": read_rust, ".py": read_python}


class Index:
    """Every function of a repository and the names each one calls."""

    def __init__(self, functions, calls, language):
        self.functions = [Function(*f) for f in functions]
        self.calls = [set(names) for names in calls]
        self.by_name = collections.defaultdict(list)
        for i, function in enumerate(self.functions):
            self.by_name[function.name].append(i)
        self.callers = collections.defaultdict(set)
        for i, names in enumerate(self.calls):
            for name in names:
                self.callers[name].add(i)
        self.dotted_for_functions = language == "python"

    @staticmethod
    def read(repo):
        """Parse every source file of the repository's language."""
        checkout = common.ensure_checkout(repo)
        suffix = {"rust": ".rs", "python": ".py"}[repo["language"]]
        reader = READERS[suffix]
        every_function, every_call = [], []
        for path in common.tracked_files(checkout):
            if not path.endswith(suffix):
                continue
            try:
                with open(os.path.join(checkout, path), encoding="utf-8") as handle:
                    text = handle.read()
            except (OSError, UnicodeDecodeError):
                continue
            if len(text) > 4_000_000:
                continue  # generated blobs and parser stress tests
            functions, calls = reader(path, text)
            every_function.extend(tuple(f) for f in functions)
            every_call.extend(sorted(names) for names in calls)
        return every_function, every_call, repo["language"]

    def unique(self, name):
        """The one definition of `name`, or None."""
        found = self.by_name.get(name, ())
        return found[0] if len(found) == 1 else None

    def reaches(self, name):
        """The written forms that can call the uniquely defined `name`.

        A method is called through a receiver, or in Rust by path
        (`Type::name`). A Rust function is called bare or by path, never
        through a receiver. A Python function is called bare or as a module
        attribute.
        """
        target = self.functions[self.unique(name)]
        if target.is_method:
            kinds = (DOTTED,) if self.dotted_for_functions else (DOTTED, PATHED)
        else:
            kinds = (BARE, DOTTED) if self.dotted_for_functions else (BARE, PATHED)
        return [kind + name for kind in kinds]

    def calls_name(self, i, name):
        """Does function `i` call the uniquely defined `name`?"""
        return any(form in self.calls[i] for form in self.reaches(name))

    def called_names(self, i):
        """Uniquely defined names function `i` calls, in a fixed order."""
        names = sorted({form[2:] for form in self.calls[i]})
        return [n for n in names if self.unique(n) is not None and self.calls_name(i, n)]

    def callers_of(self, name):
        """Functions that call the uniquely defined `name`, without itself."""
        target = self.unique(name)
        found = set()
        for form in self.reaches(name):
            found |= self.callers.get(form, set())
        found.discard(target)
        return sorted(found)

    def describe(self, i):
        function = self.functions[i]
        return {"file": function.path, "name": function.name}


def load_index(repo):
    cache = os.path.join(common.CACHE, "keys")
    os.makedirs(cache, exist_ok=True)
    stamp = hashlib.sha256(open(os.path.abspath(__file__), "rb").read()).hexdigest()[:10]
    path = os.path.join(cache, f"{repo['name']}-{repo['commit'][:12]}-{stamp}.pkl")
    if os.path.exists(path):
        with open(path, "rb") as handle:
            return Index(*pickle.load(handle))
    data = Index.read(repo)
    with open(path, "wb") as handle:
        pickle.dump(data, handle)
    return Index(*data)


# --------------------------------------------------------------------------
# Keys
# --------------------------------------------------------------------------


def described(index, ids):
    """Functions as file-and-name pairs, each pair once."""
    out = []
    for i in ids:
        item = index.describe(i)
        if item not in out:
            out.append(item)
    return out


def key_callers(index, task):
    return described(index, index.callers_of(task["target"]))


def is_distinctive(name):
    """Two words or more: unlikely to also be a method of an outside type."""
    return "_" in name.strip("_") and len(name) >= 8


def two_hops(index, name):
    """Direct callers, and the callers of each direct caller.

    The second hop is only followed by text where it is safe: the caller
    is defined once and has a distinctive name. A test function is a leaf,
    since nothing calls a test.
    """
    first = index.callers_of(name)
    reached = set(first)
    for i in first:
        if index.functions[i].is_test:
            continue
        caller = index.functions[i].name
        if index.unique(caller) is None or not is_distinctive(caller):
            raise ValueError(f"caller `{caller}` of `{name}` cannot be followed by text")
        reached.update(index.callers_of(caller))
    reached.discard(index.unique(name))
    return sorted(reached)


def key_impact(index, task):
    return described(index, two_hops(index, task["target"]))


def key_tests(index, task):
    reached = two_hops(index, task["target"])
    return described(index, [i for i in reached if index.functions[i].is_test])


def key_path(index, task):
    """One shortest chain of calls, as an example; any real chain scores."""
    chain = shortest_chain(index, task["source"], task["target"], limit=8)
    return [index.describe(i) for i in chain] if chain else None


def shortest_chain(index, source, target, limit):
    start, goal = index.unique(source), index.unique(target)
    if start is None or goal is None:
        return None
    previous = {start: None}
    frontier = [start]
    for _ in range(limit):
        following = []
        for i in frontier:
            for name in index.called_names(i):
                j = index.unique(name)
                if j in previous:
                    continue
                previous[j] = i
                if j == goal:
                    chain = [j]
                    while previous[chain[-1]] is not None:
                        chain.append(previous[chain[-1]])
                    return chain[::-1]
                following.append(j)
        frontier = following
    return None


def chain_is_real(index, task, answer):
    """Does the answered chain run from source to target along real calls?"""
    names = [item.get("name", "").split("::")[-1].split(".")[-1] for item in answer]
    if len(names) < 2 or names[0] != task["source"] or names[-1] != task["target"]:
        return False
    for caller, callee in zip(names, names[1:]):
        i, j = index.unique(caller), index.unique(callee)
        if i is None or j is None or not index.calls_name(i, callee):
            return False
    return True


def key_string(index, task, repo):
    """The one file holding the literal."""
    checkout = common.checkout_path(repo)
    needle = task["needle"]
    found = []
    for path in common.tracked_files(checkout):
        try:
            with open(os.path.join(checkout, path), encoding="utf-8") as handle:
                if needle in handle.read():
                    found.append(path)
        except (OSError, UnicodeDecodeError):
            continue
    return [{"file": path} for path in found]


KEYS = {"callers": key_callers, "impact": key_impact, "tests": key_tests, "path": key_path}


def compute_key(index, task, repo):
    if task["type"] == "string":
        return key_string(index, task, repo)
    return KEYS[task["type"]](index, task)


# --------------------------------------------------------------------------
# Choosing targets
# --------------------------------------------------------------------------


def rank(repo, kind, name):
    """A fixed pseudo-random order, so targets are not picked by taste."""
    return hashlib.sha256(f"{repo}:{kind}:{name}".encode()).hexdigest()


def is_plain_target(index, i):
    """A non-test function with a distinctive, lower-case, two-word name."""
    function = index.functions[i]
    name = function.name
    return (
        not function.is_test
        and "_" in name.strip("_")
        and len(name) >= 10
        and name == name.lower()
        and not name.startswith("test")
        and "/tests/" not in "/" + function.path
        and "test" not in os.path.basename(function.path)
    )


def propose(index, repo_name, per_type=5):
    files = lambda ids: len({index.functions[i].path for i in ids})  # noqa: E731
    out = collections.defaultdict(list)
    candidates = [
        index.functions[ids[0]].name
        for name, ids in index.by_name.items()
        if len(ids) == 1 and is_plain_target(index, ids[0])
    ]
    for name in sorted(candidates, key=lambda n: rank(repo_name, "callers", n)):
        callers = index.callers_of(name)
        if 6 <= len(callers) <= 20 and files(callers) >= 3:
            out["callers"].append((name, len(callers)))
            if len(out["callers"]) >= per_type:
                break
    for name in sorted(candidates, key=lambda n: rank(repo_name, "impact", n)):
        callers = index.callers_of(name)
        if not 2 <= len(callers) <= 10:
            continue
        try:
            reached = two_hops(index, name)
        except ValueError:
            continue
        if 5 <= len(reached) <= 40 and len(reached) > len(callers):
            out["impact"].append((name, len(callers), len(reached)))
            if len(out["impact"]) >= per_type:
                break
    for name in sorted(candidates, key=lambda n: rank(repo_name, "tests", n)):
        try:
            reached = two_hops(index, name)
        except ValueError:
            continue
        tests = [i for i in reached if index.functions[i].is_test]
        direct = [i for i in index.callers_of(name) if index.functions[i].is_test]
        if 3 <= len(tests) <= 25 and len(tests) > len(direct):
            out["tests"].append((name, len(direct), len(tests)))
            if len(out["tests"]) >= per_type:
                break
    for name in sorted(candidates, key=lambda n: rank(repo_name, "path", n)):
        start = index.unique(name)
        # Walk exactly three calls down through uniquely named functions.
        level = {start}
        seen = {start}
        for _ in range(3):
            following = set()
            for i in level:
                for callee in index.called_names(i):
                    j = index.unique(callee)
                    if j not in seen and is_plain_target(index, j):
                        following.add(j)
            seen |= following
            level = following
        ends = sorted(level, key=lambda j: rank(repo_name, "path-end", index.functions[j].name))
        if ends:
            end = index.functions[ends[0]].name
            chain = shortest_chain(index, name, end, limit=8)
            if chain and len(chain) == 4:
                out["path"].append((name, end, [index.functions[i].name for i in chain]))
                if len(out["path"]) >= per_type:
                    break
    return out


_LITERAL = re.compile(r'"([A-Za-z][A-Za-z ,.\'-]{34,70}[a-z.])"')


def propose_string(repo, wanted=3):
    """Message-like string literals that occur exactly once in the repository."""
    import subprocess

    checkout = common.checkout_path(repo)
    suffix = {"rust": ".rs", "python": ".py"}[repo["language"]]
    files = [f for f in common.tracked_files(checkout) if f.endswith(suffix)]
    found = []
    for path in sorted(files, key=lambda f: rank(repo["name"], "string-file", f))[:400]:
        try:
            with open(os.path.join(checkout, path), encoding="utf-8") as handle:
                text = handle.read()
        except (OSError, UnicodeDecodeError):
            continue
        literals = sorted(set(_LITERAL.findall(text)), key=lambda t: rank(repo["name"], "string", t))
        for literal in literals[:1]:
            if literal.count(" ") < 4:
                continue
            hits = subprocess.run(
                ["git", "grep", "-F", "-c", "-e", literal], cwd=checkout, capture_output=True, text=True
            ).stdout.split("\n")
            counts = [int(h.rsplit(":", 1)[1]) for h in hits if h]
            if len(counts) == 1 and counts[0] == 1:
                found.append((literal, path))
        if len(found) >= wanted:
            break
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("propose", help="list candidate targets in their fixed order")
    p.add_argument("--repo", required=True)
    p = sub.add_parser("key", help="print the key of one task")
    p.add_argument("--task", required=True)
    sub.add_parser("check", help="recompute every key in tasks.json and compare")
    args = parser.parse_args()

    if args.command == "propose":
        (repo,) = common.load_repos([args.repo])
        index = load_index(repo)
        print(f"{repo['name']}: {len(index.functions)} functions, {len(index.by_name)} names")
        for kind, rows in propose(index, repo["name"]).items():
            print(f"-- {kind}")
            for row in rows:
                print("  ", row)
        print("-- string")
        for row in propose_string(repo):
            print("  ", row)
        return

    with open(os.path.join(common.HOME, "tasks.json")) as handle:
        # Compiler-keyed tasks are recomputed by resolved.py.
        tasks = [t for t in json.load(handle)["tasks"] if t.get("keyed_by") != "compiler"]
    repos = {repo["name"]: repo for repo in common.load_repos()}
    if args.command == "key":
        (task,) = [t for t in tasks if t["id"] == args.task]
        repo = repos[task["repo"]]
        print(json.dumps(compute_key(load_index(repo), task, repo), indent=2))
        return
    failed = 0
    for task in tasks:
        repo = repos[task["repo"]]
        key = compute_key(load_index(repo), task, repo)
        same = key == task["key"]
        failed += not same
        print(f"{task['id']:<28} {'ok' if same else 'DIFFERS'}  ({len(key or [])} items)")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
